use std::{
    io,
    path::Path,
    sync::{
        PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use anyhow::{Context as _, Result};
use crossterm::{
    cursor::{SetCursorStyle, Show},
    event::{
        DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, EnableMouseCapture,
        Event, EventStream, KeyboardEnhancementFlags, PopKeyboardEnhancementFlags,
        PushKeyboardEnhancementFlags,
    },
    execute, queue,
    terminal::{BeginSynchronizedUpdate, EndSynchronizedUpdate},
};
use futures::StreamExt as _;
use pwf_client::{key_bindings::KeyBindings, view_state::TuiViewState};
use ratatui::DefaultTerminal;
use tokio::{
    sync::{mpsc, oneshot},
    task::JoinHandle,
    time::{Instant, MissedTickBehavior},
};

use crate::{
    StartupTarget,
    app::{App, Effect, Pending, StartupEdit},
    backend::{self, WorkerEvent},
    browser::{ProjectScope, RecordId},
    feed,
    keymap::Keymap,
    nvim_editor::{CursorShape, CursorStyle, NvimEditor, NvimEvent},
    references, view,
    view_state::ViewStateWriter,
};

/// Whether the terminal holds the inline editor's key reporting and cursor style.
static INLINE_EDIT_MODES: AtomicBool = AtomicBool::new(false);

/// Owns the terminal's raw mode, alternate screen, mouse, and bracketed paste, restoring them
/// when dropped and on panic.
pub(crate) struct TerminalSession {
    terminal: DefaultTerminal,
}

impl TerminalSession {
    pub(crate) fn new() -> Result<Self> {
        let terminal = match ratatui::try_init() {
            Ok(terminal) => terminal,
            Err(error) => {
                restore_terminal();
                return Err(error.into());
            }
        };
        let mut session = Self { terminal };
        let previous_hook = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            restore_terminal();
            previous_hook(info);
        }));
        execute!(
            session.terminal.backend_mut(),
            EnableBracketedPaste,
            EnableMouseCapture
        )?;
        Ok(session)
    }

    /// Disambiguated keys let nvim tell chords such as Ctrl-M, Ctrl-I, and Ctrl-Backspace apart.
    fn enter_inline_edit_modes(&mut self) -> Result<()> {
        INLINE_EDIT_MODES.store(true, Ordering::Relaxed);
        ignore_unsupported(execute!(
            self.terminal.backend_mut(),
            PushKeyboardEnhancementFlags(KeyboardEnhancementFlags::DISAMBIGUATE_ESCAPE_CODES)
        ))
    }

    fn leave_inline_edit_modes(&mut self) -> Result<()> {
        INLINE_EDIT_MODES.store(false, Ordering::Relaxed);
        ignore_unsupported(execute!(
            self.terminal.backend_mut(),
            PopKeyboardEnhancementFlags,
            SetCursorStyle::DefaultUserShape
        ))
    }

    fn set_cursor_style(&mut self, style: Option<CursorStyle>) -> Result<()> {
        let style = match style.map(|style| (style.shape, style.blinking)) {
            None => SetCursorStyle::DefaultUserShape,
            Some((CursorShape::Block, true)) => SetCursorStyle::BlinkingBlock,
            Some((CursorShape::Block, false)) => SetCursorStyle::SteadyBlock,
            Some((CursorShape::Bar, true)) => SetCursorStyle::BlinkingBar,
            Some((CursorShape::Bar, false)) => SetCursorStyle::SteadyBar,
            Some((CursorShape::Underline, true)) => SetCursorStyle::BlinkingUnderScore,
            Some((CursorShape::Underline, false)) => SetCursorStyle::SteadyUnderScore,
        };
        Ok(execute!(self.terminal.backend_mut(), style)?)
    }

    pub(crate) fn draw(&mut self, render: impl FnOnce(&mut ratatui::Frame)) -> Result<()> {
        queue!(self.terminal.backend_mut(), BeginSynchronizedUpdate)?;
        let drawn = self.terminal.draw(render).map(|_| ());
        let ended = execute!(self.terminal.backend_mut(), EndSynchronizedUpdate);
        drawn?;
        ended?;
        Ok(())
    }
}

/// The Windows console API cannot change key reporting.
fn ignore_unsupported(result: io::Result<()>) -> Result<()> {
    match result {
        Err(error) if error.kind() == io::ErrorKind::Unsupported => Ok(()),
        result => Ok(result?),
    }
}

fn restore_terminal() {
    if INLINE_EDIT_MODES.swap(false, Ordering::Relaxed) {
        let _ = execute!(
            io::stdout(),
            PopKeyboardEnhancementFlags,
            SetCursorStyle::DefaultUserShape
        );
    }
    let _ = execute!(
        io::stdout(),
        DisableBracketedPaste,
        DisableMouseCapture,
        Show,
        EndSynchronizedUpdate
    );
    ratatui::restore();
}

impl Drop for TerminalSession {
    fn drop(&mut self) {
        restore_terminal();
    }
}

pub(crate) const FRAME_INTERVAL: Duration = Duration::from_nanos(1_000_000_000 / 60);
/// nvim already batches each redraw into one flush, so its frames wait less.
const NVIM_FRAME_INTERVAL: Duration = Duration::from_millis(4);
/// Bounds how long the first load waits for the change stream before reading without it.
const FEED_STARTUP_WAIT: Duration = Duration::from_millis(300);
const FEED_EVENTS_BUFFER: usize = 4;

struct Runtime {
    app: App,
    input: EventStream,
    terminal: TerminalSession,
    events: mpsc::Sender<WorkerEvent>,
    worker: Option<JoinHandle<()>>,
    nvim_editor: Option<NvimEditor>,
    /// Starts a resident nvim after the next frame measures the editor pane.
    nvim_editor_wanted: bool,
    feed: JoinHandle<()>,
    view_state: Option<ViewStateWriter>,
    confirmation_reply: Option<oneshot::Sender<bool>>,
    request_id: u64,
}

impl Drop for Runtime {
    fn drop(&mut self) {
        if let Some(worker) = &self.worker {
            worker.abort();
        }
        self.feed.abort();
    }
}

pub(super) async fn run(target: Option<StartupTarget>) -> Result<()> {
    let (events, mut incoming) = mpsc::channel(8);
    let (feed_events, mut feed_incoming) = mpsc::channel(FEED_EVENTS_BUFFER);
    let mut runtime = Runtime::new(target, events, feed_events)?;
    runtime.restore_key_bindings();
    runtime.restore_view_state();
    // Subscribe before the first load so that no change falls between them.
    let startup_wait = tokio::time::sleep(FEED_STARTUP_WAIT);
    tokio::pin!(startup_wait);
    let mut startup_load_pending = true;
    let mut startup_frame_pending = true;
    let mut tick = tokio::time::interval(Duration::from_millis(120));
    tick.set_missed_tick_behavior(MissedTickBehavior::Skip);
    let mut frame_next = Instant::now();
    let mut redraw = true;
    loop {
        if redraw && Instant::now() >= frame_next {
            (frame_next, redraw) = runtime.draw_frame()?;
        }
        let effect = tokio::select! {
            event = runtime.input.next() => match event {
                Some(Ok(Event::Key(key))) => {
                    // nvim's flush draws the edited frame; drawing now would hold it behind the frame limit.
                    redraw |= key.kind != crossterm::event::KeyEventKind::Release
                        && (runtime.app.inline_edit.is_none() || runtime.app.notice.details.is_some());
                    runtime.app.handle_key(key)
                },
                Some(Ok(Event::Paste(text))) => { redraw |= runtime.app.inline_edit.is_none(); runtime.app.paste(&text) }
                Some(Ok(Event::Mouse(mouse))) => {
                    let (changed, effect) = runtime.app.handle_mouse(mouse);
                    redraw |= changed;
                    effect
                }
                Some(Ok(Event::Resize(..) | Event::FocusGained)) => {
                    runtime.app.mouse_targets.clear();
                    redraw = true;
                    None
                }
                Some(Ok(_)) => None,
                Some(Err(error)) => return Err(error.into()),
                None => return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "Terminal input closed.").into()),
            },
            event = incoming.recv() => {
                if startup_frame_pending && matches!(&event, Some(WorkerEvent::Finished {
                    id, result: Ok(backend::Outcome::Loaded(_)),
                }) if runtime.app.pending.as_ref().is_some_and(|pending| pending.id == *id)) {
                    startup_frame_pending = false;
                    frame_next = Instant::now();
                }
                redraw = true;
                runtime.worker_event(event)
            },
            error = next_view_state_error(&mut runtime.view_state) => {
                runtime.app.notify(error, true);
                redraw = true;
                None
            },
            event = next_nvim_event(&mut runtime.nvim_editor) => {
                // The resident instance redraws and exits invisibly unless it is editing.
                redraw |= runtime.app.inline_edit.is_some() || matches!(event, NvimEvent::Error(_));
                match event {
                    NvimEvent::Redraw => None,
                    NvimEvent::Error(message) => { runtime.app.notify(message, true); None }
                    NvimEvent::Done => runtime.finish_inline_edit(None)?,
                    NvimEvent::Exited { error } => runtime.nvim_editor_exited(error)?,
                }
            },
            Some(event) = feed_incoming.recv() => {
                redraw = true;
                let effect = runtime.app.feed_event(event);
                if startup_load_pending {
                    startup_load_pending = false;
                    Some(runtime.app.startup())
                } else {
                    effect
                }
            },
            () = &mut startup_wait, if startup_load_pending => {
                startup_load_pending = false;
                Some(runtime.app.startup())
            },
            _ = tick.tick(), if runtime.app.pending.is_some() => {
                runtime.app.tick = runtime.app.tick.wrapping_add(1);
                redraw = true;
                None
            },
            () = tokio::time::sleep_until(frame_next), if redraw => continue,
        };
        if runtime.apply(effect).await? {
            return Ok(());
        }
        let deferred = runtime.app.deferred_reload();
        redraw |= deferred.is_some();
        if runtime.apply(deferred).await? {
            return Ok(());
        }
    }
}

async fn next_view_state_error(writer: &mut Option<ViewStateWriter>) -> String {
    match writer {
        Some(writer) => writer.next_error().await,
        None => std::future::pending().await,
    }
}

async fn next_nvim_event(editor: &mut Option<NvimEditor>) -> NvimEvent {
    match editor {
        Some(editor) => editor.next_event().await,
        None => std::future::pending().await,
    }
}

impl Runtime {
    fn new(
        target: Option<StartupTarget>,
        events: mpsc::Sender<WorkerEvent>,
        feed_events: mpsc::Sender<feed::FeedEvent>,
    ) -> Result<Self> {
        let mut app = match target {
            Some(StartupTarget::Project(id)) => App::new(ProjectScope::Project(id)),
            Some(StartupTarget::Task(id)) => {
                let mut app = App::new(ProjectScope::Project(id.project_id().clone()));
                app.startup_edit = Some(StartupEdit::Requested(id));
                app
            }
            None => App::new(ProjectScope::Directory(
                std::env::current_dir().context("Cannot read the working directory.")?,
            )),
        };
        app.home_directory = std::env::home_dir();
        Ok(Self {
            app,
            terminal: TerminalSession::new()?,
            input: EventStream::new(),
            events,
            worker: None,
            nvim_editor: None,
            nvim_editor_wanted: true,
            feed: tokio::spawn(feed::follow(feed_events)),
            view_state: None,
            confirmation_reply: None,
            request_id: 0,
        })
    }

    /// Reads the configured keys before the first frame; an invalid file keeps every default.
    fn restore_key_bindings(&mut self) {
        let Some(path) = KeyBindings::path() else {
            return;
        };
        let keymap = KeyBindings::load_from(&path)
            .map_err(anyhow::Error::new)
            .and_then(|bindings| {
                Keymap::new(&bindings)
                    .with_context(|| format!("invalid key bindings {}", path.display()))
            });
        match keymap {
            Ok(keymap) => self.app.keymap = keymap,
            Err(error) => self
                .app
                .notify(format!("Using the default keys: {error:#}"), true),
        }
    }

    /// Reads the remembered list choice before the first frame; an unreadable file keeps the
    /// list shown and is replaced by the next change.
    fn restore_view_state(&mut self) {
        let Some(path) = TuiViewState::path() else {
            return;
        };
        match TuiViewState::load_from(&path) {
            Ok(state) => self.app.records_hidden = state.records_hidden,
            Err(error) => self.app.notify(
                format!("Showing the list; the remembered choice is unreadable: {error:#}"),
                true,
            ),
        }
        self.view_state = Some(ViewStateWriter::spawn(path, self.app.records_hidden));
    }

    /// Returns when the next frame may draw and whether one is already needed.
    fn draw_frame(&mut self) -> Result<(Instant, bool)> {
        self.terminal
            .draw(|frame| view::render(frame, &mut self.app))?;
        let frame_interval = if self.app.inline_edit.is_some() {
            NVIM_FRAME_INTERVAL
        } else {
            FRAME_INTERVAL
        };
        Ok((Instant::now() + frame_interval, self.sync_nvim_editor()?))
    }

    /// Starts a requested resident nvim, sizes it to the editor pane drawn this frame, and
    /// mirrors its cursor shape while editing; reports whether another frame must show an error.
    fn sync_nvim_editor(&mut self) -> Result<bool> {
        if self.nvim_editor.is_none() && self.nvim_editor_wanted {
            self.nvim_editor_wanted = false;
            // A failed background start stays silent; Enter retries and reports the error.
            self.nvim_editor = NvimEditor::spawn().ok();
        }
        let Some(editor) = &mut self.nvim_editor else {
            return Ok(false);
        };
        let area = self.app.editor_area;
        let resized = editor.resize(area.width, area.height);
        if let Some(edit) = &self.app.inline_edit {
            let style = edit
                .screen
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .cursor_style();
            if style != editor.cursor_style_applied {
                editor.cursor_style_applied = style;
                self.terminal.set_cursor_style(style)?;
            }
        }
        match resized {
            Ok(()) => Ok(false),
            Err(error) => {
                self.app.notify(format!("{error:#}"), true);
                Ok(true)
            }
        }
    }

    fn start_inline_edit(&mut self, id: RecordId, path: &Path) -> Result<()> {
        let editor = match self.nvim_editor.take() {
            Some(editor) => editor,
            None => match NvimEditor::spawn() {
                Ok(editor) => editor,
                Err(error) => {
                    self.app.notify(format!("{error:#}"), true);
                    return Ok(());
                }
            },
        };
        let editor = self.nvim_editor.insert(editor);
        if let Err(error) = editor.open(path) {
            self.app.notify(format!("{error:#}"), true);
            return Ok(());
        }
        self.terminal.enter_inline_edit_modes()?;
        self.app.inline_edit_started(id, editor.screen());
        Ok(())
    }

    fn finish_inline_edit(&mut self, error: Option<String>) -> Result<Option<Effect>> {
        if let Some(editor) = &mut self.nvim_editor {
            editor.cursor_style_applied = None;
        }
        if self.app.inline_edit.is_none() {
            return Ok(None);
        }
        self.terminal.leave_inline_edit_modes()?;
        Ok(self.app.inline_edit_finished(error))
    }

    /// Replaces an instance that worked and then quit, such as after `:wq`; one that never drew
    /// a frame is not restarted until Enter, so a failing configuration cannot loop.
    fn nvim_editor_exited(&mut self, error: Option<String>) -> Result<Option<Effect>> {
        let drawn = self.nvim_editor.take().is_some_and(|editor| editor.drawn);
        self.nvim_editor_wanted = drawn;
        if self.app.inline_edit.is_none() {
            return Ok(None);
        }
        self.finish_inline_edit(error)
    }

    async fn shutdown_nvim_editor(&mut self) {
        if let Some(editor) = self.nvim_editor.take() {
            editor.shutdown().await;
        }
    }

    fn worker_event(&mut self, event: Option<WorkerEvent>) -> Option<Effect> {
        let event = event?;
        let id = match &event {
            WorkerEvent::Projects { id, .. }
            | WorkerEvent::Finished { id, .. }
            | WorkerEvent::Confirm { id, .. } => *id,
        };
        if self
            .app
            .pending
            .as_ref()
            .is_none_or(|pending| pending.id != id)
        {
            return None;
        }
        match event {
            WorkerEvent::Projects { projects, .. } => {
                self.app.browser.projects = projects;
                None
            }
            WorkerEvent::Finished { id, result } => {
                self.worker = None;
                self.confirmation_reply = None;
                self.app.finished(id, result)
            }
            WorkerEvent::Confirm {
                question, reply, ..
            } => {
                self.confirmation_reply = Some(reply);
                self.app.ask_server(question);
                None
            }
        }
    }

    async fn apply(&mut self, effect: Option<Effect>) -> Result<bool> {
        let Some(effect) = effect else {
            return Ok(false);
        };
        match effect {
            Effect::Work(work) => self.start_work(work),
            Effect::CancelRead => self.cancel_read(),
            Effect::Confirm(confirmed) => {
                if let Some(reply) = self.confirmation_reply.take() {
                    let _ = reply.send(confirmed);
                }
            }
            Effect::EditInline { id, path } => self.start_inline_edit(id, &path)?,
            Effect::EditorInput(input) => {
                if let Some(editor) = &self.nvim_editor
                    && let Err(error) = editor.send(input)
                {
                    self.app.notify(format!("{error:#}"), true);
                }
            }
            Effect::Copy(text) => match references::copy(&text) {
                Ok(()) => self.app.notify(
                    "Sent references to the terminal clipboard (OSC 52). x exports them to a file.",
                    false,
                ),
                Err(error) => self.app.notify(format!("{error:#}"), true),
            },
            Effect::RememberRecordsHidden(hidden) => {
                if let Some(writer) = &self.view_state {
                    writer.remember(hidden);
                }
            }
            Effect::Quit => {
                self.shutdown_nvim_editor().await;
                if let Some(writer) = self.view_state.take() {
                    writer.finish().await;
                }
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn start_work(&mut self, work: backend::Work) {
        if self.app.pending.is_some() {
            return;
        }
        if matches!(work, backend::Work::Load { .. }) {
            self.app.loading_records();
        }
        self.request_id = self.request_id.wrapping_add(1);
        let id = self.request_id;
        self.app.pending = Some(Pending {
            id,
            writes: work.writes(),
        });
        self.worker = Some(tokio::spawn(backend::run(work, id, self.events.clone())));
    }

    fn cancel_read(&mut self) {
        if self
            .app
            .pending
            .as_ref()
            .is_none_or(|pending| pending.writes)
        {
            return;
        }
        if let Some(worker) = self.worker.take() {
            worker.abort();
        }
        self.app.pending = None;
        self.app.notify(
            "Read cancelled; previous records and input retained.",
            false,
        );
    }
}
