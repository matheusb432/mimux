//! One tab's terminal: a server terminal stream feeding a [`TerminalEngine`] on its own thread.
//!
//! [`TabTerminal::start`] spawns two workers. The stream task runs on the caller's Tokio runtime:
//! it attaches to the session through [`TerminalStreamConnector`], forwards output to the
//! engine, publishes the session's recent files, and sends input, terminal replies, resizes, and
//! visibility back. The terminal thread
//! owns the engine: it turns [`UserInput`] into program input, selections, and scrolling, and
//! publishes frames, program state, and events. Every handle method returns immediately, so the
//! GTK main thread never waits on either worker.
//! [`TabTerminal::start_program`] replaces the stream with a local program on a pseudo-terminal,
//! for development windows that run without a server and for the Settings tab's picker.
//!
//! A transport loss keeps the tab terminal and reattaches after a bounded backoff; a session end,
//! a rejection, or [`TabTerminal::close`] ends it with a [`TabTerminalEnd`]. The engine is dropped
//! only after the stream task stops, and [`AttachmentState::Ended`] is published only after both
//! workers stopped.
//!
//! [`TerminalEngine`]: mimux_terminal_engine::TerminalEngine

mod program;
mod reattachment;
mod stream;
mod terminal_thread;
mod user_input;

use std::{
    process::ExitStatus,
    sync::{Arc, Mutex},
    time::Instant,
};

use mimux_models::{HostSession, RecentFiles};
use mimux_terminal_engine::{
    ClipboardDestination, ClipboardWrite, EngineOptions, RenderFrame, SurfaceLayout,
    TerminalDefaults,
};
use mimux_wire::terminal::{
    TerminalData, TerminalDimensions, TerminalDimensionsError, TerminalRejection,
    TerminalVisibility,
};
pub use program::ProgramCommand;
pub use stream::{AttachError, TerminalStreamConnector};
pub use terminal_thread::TerminalThreadError;
use tokio::sync::{mpsc, oneshot, watch};
use tokio_util::sync::CancellationToken;
pub(crate) use user_input::KeyIdentity;
pub use user_input::{
    BindingAction, BindingInput, InputSettings, PointerAction, PointerInput, ScrollInput,
    UserInput, ViewportScroll,
};

use self::{
    program::Program, reattachment::Finish, stream::StreamChannels, terminal_thread::TerminalThread,
};

/// Output chunks, each at most one stream frame, queued for the engine before the stream stops
/// reading and backpressures the server.
const ENGINE_INPUT_CAPACITY: usize = 16;
/// Input chunks queued for the stream; typing and pastes stay far below this while attached.
const INPUT_CAPACITY: usize = 64;
/// User input queued for the terminal thread, which applies it ahead of program output.
const USER_INPUT_CAPACITY: usize = 256;
const REPLY_CAPACITY: usize = 16;
const EVENT_CAPACITY: usize = 32;

/// What the configuration decides about a running tab terminal: the engine's defaults and the
/// input settings, both of which change when the configuration reloads.
#[derive(Clone, Debug, PartialEq)]
pub struct TerminalSettings {
    pub defaults: TerminalDefaults,
    pub input: InputSettings,
}

/// What a tab terminal attaches to and how its engine starts.
#[derive(Clone, Debug)]
pub struct TabTerminalOptions {
    /// A session on this machine's multiplexer, or on a configured host through the server.
    pub target: HostSession,
    pub engine: EngineOptions,
    /// The configured colors and cursor the engine starts with and returns to on reset.
    pub defaults: TerminalDefaults,
    /// Whether the tab shows its terminal; a hidden tmux attachment stops sizing shared windows.
    pub visibility: TerminalVisibility,
}

/// How a development terminal's engine starts around a local program.
#[derive(Clone, Debug)]
pub struct ProgramTerminalOptions {
    pub engine: EngineOptions,
    /// The configured colors and cursor the engine starts with and returns to on reset.
    pub defaults: TerminalDefaults,
}

/// What feeds a tab terminal's engine.
enum Source {
    Stream {
        connector: Box<TerminalStreamConnector>,
        target: HostSession,
    },
    Program(Program),
}

/// The stream attachment's progress, which the window shows beside the terminal.
#[derive(Clone, Debug)]
pub enum AttachmentState {
    Connecting,
    Attached,
    /// The transport failed; the tab terminal reattaches at `retry_at` or on
    /// [`TabTerminal::retry_now`].
    Disconnected {
        cause: Arc<AttachError>,
        retry_at: Instant,
    },
    /// Both workers stopped; the tab terminal does nothing further.
    Ended(TabTerminalEnd),
}

/// Why a tab terminal ended, for the window shell to map to saved-tab effects.
#[derive(Clone, Debug)]
pub enum TabTerminalEnd {
    /// The server announced that the session exited or its client detached, or the local program
    /// exited successfully.
    SessionEnded,
    /// The server refused to attach the session, such as when it no longer exists.
    Rejected(TerminalRejection),
    /// The owner closed the tab terminal.
    Closed,
    /// The terminal thread failed, so its stream was closed.
    TerminalFailed(Arc<TerminalThreadError>),
    /// The local program exited with a failure status or a signal ended it, after its last output
    /// reached the engine.
    ProgramFailed(ExitStatus),
}

/// State the program in the terminal reported.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ProgramState {
    /// The title set through OSC 0 or 2; empty until the program sets one.
    pub title: String,
    /// The working directory reported through OSC 7, 9, or 1337.
    pub working_directory: Option<String>,
}

/// A discrete request from the program in the terminal, or from the user's input to it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum TabTerminalEvent {
    Bell,
    Clipboard(ClipboardRequest),
}

/// Something only the window's toolkit can do with a clipboard.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ClipboardRequest {
    /// Replaces a clipboard's text, for a copy, a finished selection, or the program (OSC 52).
    Write(ClipboardWrite),
    /// Reads a clipboard's text and answers with [`UserInput::Paste`].
    Paste(ClipboardDestination),
    /// The text could run commands; answer with a confirmed [`UserInput::Paste`] once the user
    /// agrees.
    ConfirmPaste(String),
}

/// Sends [`UserInput`] to a tab terminal without waiting; clones reach the same terminal.
#[derive(Clone, Debug)]
pub struct UserInputSender(mpsc::Sender<UserInput>);

impl UserInputSender {
    pub fn send(&self, input: UserInput) -> Result<(), SendInputError> {
        self.0.try_send(input).map_err(|error| match error {
            mpsc::error::TrySendError::Full(_) => SendInputError::Full,
            mpsc::error::TrySendError::Closed(_) => SendInputError::Ended,
        })
    }

    /// Whether both senders reach the same tab terminal.
    #[must_use]
    pub fn same_terminal(&self, other: &Self) -> bool {
        self.0.same_channel(&other.0)
    }
}

/// Program events in order; the terminal thread drops events while this queue is full.
pub struct TabTerminalEvents(mpsc::Receiver<TabTerminalEvent>);

impl TabTerminalEvents {
    /// Waits for the next event; `None` after the terminal thread stopped and the queue drained.
    pub async fn next(&mut self) -> Option<TabTerminalEvent> {
        self.0.recv().await
    }
}

/// The engine's latest render frame, shared with the renderer.
///
/// The terminal thread updates it only when the lock is free and retries shortly after, so a
/// renderer holding the frame delays updates without stalling the terminal.
#[derive(Clone)]
pub struct FrameSlot(Arc<Mutex<RenderFrame>>);

impl FrameSlot {
    /// Runs `read` on the frame, such as drawing its damaged rows and clearing their damage.
    pub fn with_frame<R>(&self, read: impl FnOnce(&mut RenderFrame) -> R) -> R {
        let mut frame = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        read(&mut frame)
    }
}

#[derive(Debug, thiserror::Error)]
pub enum StartTabTerminalError {
    #[error("the terminal grid cannot be sent to the server: {0}")]
    Dimensions(#[from] TerminalDimensionsError),
    #[error("spawning the terminal thread: {0}")]
    Thread(#[from] std::io::Error),
    #[error("starting the program on a pseudo-terminal: {0}")]
    Program(#[source] std::io::Error),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, thiserror::Error)]
pub enum SendInputError {
    #[error("the terminal input queue is full")]
    Full,
    #[error("the tab terminal ended")]
    Ended,
}

/// The owner's handle; dropping it closes the tab terminal.
pub struct TabTerminal {
    input: UserInputSender,
    settings: watch::Sender<TerminalSettings>,
    layout: watch::Sender<SurfaceLayout>,
    visibility: watch::Sender<TerminalVisibility>,
    retry: watch::Sender<()>,
    close: CancellationToken,
    attachment: watch::Receiver<AttachmentState>,
    program: watch::Receiver<ProgramState>,
    recent_files: watch::Receiver<RecentFiles>,
    frame: FrameSlot,
    frame_updates: watch::Receiver<()>,
}

impl TabTerminal {
    /// Starts attaching `options.target` with the stream task on `runtime`.
    pub fn start(
        runtime: &tokio::runtime::Handle,
        connector: TerminalStreamConnector,
        options: TabTerminalOptions,
    ) -> Result<(Self, TabTerminalEvents), StartTabTerminalError> {
        let TabTerminalOptions {
            target,
            engine,
            defaults,
            visibility,
        } = options;
        let workers = Workers {
            dimensions: grid_dimensions(engine.layout)?,
            engine,
            defaults,
            visibility,
            thread_name: format!("mimux-terminal {target}"),
        };
        Self::start_workers(
            runtime,
            Source::Stream {
                connector: Box::new(connector),
                target,
            },
            workers,
        )
    }

    /// Starts `command` on a local pseudo-terminal in place of a server stream, with the program
    /// pump on `runtime`; the tab terminal ends once the program exits and its last output drained.
    pub fn start_program(
        runtime: &tokio::runtime::Handle,
        command: &ProgramCommand,
        options: ProgramTerminalOptions,
    ) -> Result<(Self, TabTerminalEvents), StartTabTerminalError> {
        let ProgramTerminalOptions { engine, defaults } = options;
        let dimensions = grid_dimensions(engine.layout)?;
        let program = {
            let _context = runtime.enter();
            Program::spawn(command, dimensions).map_err(StartTabTerminalError::Program)?
        };
        let workers = Workers {
            engine,
            defaults,
            dimensions,
            visibility: TerminalVisibility::Shown,
            thread_name: format!("mimux-terminal {command}"),
        };
        Self::start_workers(runtime, Source::Program(program), workers)
    }

    fn start_workers(
        runtime: &tokio::runtime::Handle,
        source: Source,
        workers: Workers,
    ) -> Result<(Self, TabTerminalEvents), StartTabTerminalError> {
        let Workers {
            engine: engine_options,
            defaults,
            dimensions,
            visibility,
            thread_name,
        } = workers;
        let (output, output_receiver) = mpsc::channel(ENGINE_INPUT_CAPACITY);
        let (input, input_receiver) = mpsc::channel(INPUT_CAPACITY);
        let (user_input, user_input_receiver) = mpsc::channel(USER_INPUT_CAPACITY);
        let (replies, replies_receiver) = mpsc::channel(REPLY_CAPACITY);
        let (events, events_receiver) = mpsc::channel(EVENT_CAPACITY);
        let (settings, settings_receiver) = watch::channel(TerminalSettings {
            defaults,
            input: InputSettings::default(),
        });
        let (layout, layout_receiver) = watch::channel(engine_options.layout);
        let (dimensions, dimensions_receiver) = watch::channel(dimensions);
        let (visibility, visibility_receiver) = watch::channel(visibility);
        let (retry, retry_receiver) = watch::channel(());
        let (attachment, attachment_receiver) = watch::channel(AttachmentState::Connecting);
        let (program, program_receiver) = watch::channel(ProgramState::default());
        let (recent_files, recent_files_receiver) = watch::channel(RecentFiles::default());
        let (frame_updates, frame_updates_receiver) = watch::channel(());
        let frame = Arc::new(Mutex::new(RenderFrame::default()));
        let (thread_exit, thread_exit_receiver) = oneshot::channel();
        TerminalThread {
            engine_options,
            settings: settings_receiver,
            output: output_receiver,
            user_input: user_input_receiver,
            program_input: input,
            layout: layout_receiver,
            dimensions,
            replies,
            events,
            program,
            frame: Arc::clone(&frame),
            frame_updates,
        }
        .spawn(thread_name, thread_exit)?;
        let close = CancellationToken::new();
        let channels = StreamChannels {
            output,
            input: input_receiver,
            replies: replies_receiver,
            dimensions: dimensions_receiver,
            visibility: visibility_receiver,
            retry: retry_receiver,
            close: close.clone(),
            attachment,
            recent_files,
        };
        runtime.spawn(supervise(source, channels, thread_exit_receiver));
        Ok((
            Self {
                input: UserInputSender(user_input),
                settings,
                layout,
                visibility,
                retry,
                close,
                attachment: attachment_receiver,
                program: program_receiver,
                recent_files: recent_files_receiver,
                frame: FrameSlot(frame),
                frame_updates: frame_updates_receiver,
            },
            TabTerminalEvents(events_receiver),
        ))
    }

    /// Queues bytes for the session; bytes sent while disconnected are discarded on reattach.
    pub fn send_input(&self, data: TerminalData) -> Result<(), SendInputError> {
        self.input.send(UserInput::Bytes(data))
    }

    /// Where the window sends keys, pointer events, pastes, and selection commands; input that
    /// reaches a disconnected terminal is discarded on reattach.
    #[must_use]
    pub fn input(&self) -> UserInputSender {
        self.input.clone()
    }

    /// Applies a reloaded configuration's defaults and input settings; colors and the cursor style
    /// a program has not overridden change at once.
    pub fn set_settings(&self, settings: TerminalSettings) {
        self.settings
            .send_if_modified(|current| replace_if_changed(current, settings));
    }

    /// Lays out the terminal for a resized surface; the session follows the new grid. Call it only
    /// for a shown surface: focus and hiding keep the shared geometry.
    pub fn set_layout(&self, layout: SurfaceLayout) {
        self.layout
            .send_if_modified(|current| replace_if_changed(current, layout));
    }

    pub fn set_visibility(&self, visibility: TerminalVisibility) {
        self.visibility
            .send_if_modified(|current| replace_if_changed(current, visibility));
    }

    /// Ends a disconnected tab terminal's wait and reattaches now.
    pub fn retry_now(&self) {
        self.retry.send_replace(());
    }

    /// Detaches from the session and stops both workers; the session keeps running.
    pub fn close(&self) {
        self.close.cancel();
    }

    #[must_use]
    pub fn attachment(&self) -> watch::Receiver<AttachmentState> {
        self.attachment.clone()
    }

    #[must_use]
    pub fn program(&self) -> watch::Receiver<ProgramState> {
        self.program.clone()
    }

    /// The files the session's output named, newest first, as the server's latest snapshot lists
    /// them. Each attachment's snapshot replaces the list, and a lost attachment keeps the last
    /// one; it stays empty for sessions on other hosts and for local programs, which have none.
    #[must_use]
    pub fn recent_files(&self) -> watch::Receiver<RecentFiles> {
        self.recent_files.clone()
    }

    #[must_use]
    pub fn frame(&self) -> FrameSlot {
        self.frame.clone()
    }

    /// Changes whenever the terminal thread copied new damage into [`Self::frame`].
    #[must_use]
    pub fn frame_updates(&self) -> watch::Receiver<()> {
        self.frame_updates.clone()
    }

    /// Resolves once both workers stopped, with why the tab terminal ended.
    pub fn finished(&self) -> impl Future<Output = TabTerminalEnd> + Send + 'static {
        let mut attachment = self.attachment.clone();
        async move {
            let ended = attachment
                .wait_for(|state| matches!(state, AttachmentState::Ended(_)))
                .await;
            match ended.as_deref() {
                Ok(AttachmentState::Ended(end)) => end.clone(),
                // The supervisor publishes an end before dropping its sender, unless the runtime
                // shut down first and dropped it unfinished.
                _ => TabTerminalEnd::Closed,
            }
        }
    }
}

impl Drop for TabTerminal {
    fn drop(&mut self) {
        self.close.cancel();
    }
}

/// What the workers start with, whatever feeds the engine.
struct Workers {
    engine: EngineOptions,
    defaults: TerminalDefaults,
    dimensions: TerminalDimensions,
    visibility: TerminalVisibility,
    thread_name: String,
}

fn grid_dimensions(layout: SurfaceLayout) -> Result<TerminalDimensions, TerminalDimensionsError> {
    TerminalDimensions::try_new(
        u32::from(layout.grid.columns()),
        u32::from(layout.grid.rows()),
    )
}

/// Stores `value` and reports whether it differed, so watchers wake only for changes.
fn replace_if_changed<T: PartialEq>(slot: &mut T, value: T) -> bool {
    let changed = *slot != value;
    *slot = value;
    changed
}

/// Runs the stream task or the program pump, then lets the terminal thread drain and drop the
/// engine, and publishes the end only after both stopped.
async fn supervise(
    source: Source,
    mut channels: StreamChannels,
    thread_exit: oneshot::Receiver<Result<(), TerminalThreadError>>,
) {
    let finish = match source {
        Source::Stream { connector, target } => {
            stream::run(*connector, target, &mut channels).await
        }
        Source::Program(program) => program::run(program, &mut channels).await,
    };
    let StreamChannels {
        output, attachment, ..
    } = channels;
    drop(output);
    let end = match thread_exit.await {
        Err(_) => TabTerminalEnd::TerminalFailed(Arc::new(TerminalThreadError::Panicked)),
        Ok(Err(error)) => TabTerminalEnd::TerminalFailed(Arc::new(error)),
        Ok(Ok(())) => match finish {
            Finish::SessionEnded => TabTerminalEnd::SessionEnded,
            Finish::Rejected(rejection) => TabTerminalEnd::Rejected(rejection),
            Finish::Closed => TabTerminalEnd::Closed,
            Finish::TerminalStopped => {
                TabTerminalEnd::TerminalFailed(Arc::new(TerminalThreadError::Stopped))
            }
            Finish::ProgramFailed(status) => TabTerminalEnd::ProgramFailed(status),
        },
    };
    attachment.send_replace(AttachmentState::Ended(end));
}
