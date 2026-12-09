//! The thread that owns a tab's non-`Send` [`TerminalEngine`]: it feeds stream output to the
//! engine, applies user input and surface layouts, and publishes frames and program state without
//! blocking.

use std::{sync::TryLockError, time::Duration};

use mimux_models::terminal::TerminalVisibility;
use mimux_terminal_engine::{
    EngineError, EngineOptions, FrameDamage, OutputBatch, SurfaceLayout, TerminalEngine,
    TerminalEvent,
};
use mimux_wire::terminal::{TERMINAL_DATA_BYTES_MAX, TerminalData, TerminalDimensions};
use tokio::sync::{mpsc, oneshot, watch};

use super::{
    ClipboardRequest, ControlClickOwner, FrameSlot, OutputSequence, ProgramState, TabTerminalEvent,
    TerminalSettings, replace_if_changed,
    user_input::{InputEffects, SELECTION_AUTOSCROLL_INTERVAL, SurfaceInput, UserInput},
};

/// Output chunks applied before the next frame is published, so a flood still repaints.
const OUTPUT_BATCH_MAX: usize = 32;
/// User inputs applied before the next frame, so a burst of pointer motion costs one frame.
const USER_INPUT_BATCH_MAX: usize = 64;
/// How soon a frame update retries after the renderer held the frame.
const FRAME_RETRY_INTERVAL: Duration = Duration::from_millis(2);
/// Full reset (RIS): a fresh multiplexer attachment redraws everything from a blank screen.
const FULL_RESET: &[u8] = b"\x1bc";

/// What the stream task hands the engine, in stream order.
#[derive(Debug)]
pub(super) enum EngineInput {
    Output(TerminalData),
    /// Starts a fresh attachment's screen, discarding the previous attachment's state.
    Reset,
}

/// Why a terminal thread stopped before its stream finished.
#[derive(Debug, thiserror::Error)]
pub enum TerminalThreadError {
    #[error("starting the terminal thread's runtime: {0}")]
    Runtime(#[source] std::io::Error),
    #[error(transparent)]
    Engine(#[from] EngineError),
    #[error("the terminal thread panicked")]
    Panicked,
    #[error("the terminal thread stopped before its stream")]
    Stopped,
}

pub(super) struct TerminalThread {
    pub(super) engine_options: EngineOptions,
    pub(super) settings: watch::Receiver<TerminalSettings>,
    pub(super) output: mpsc::Receiver<EngineInput>,
    pub(super) user_input: mpsc::Receiver<UserInput>,
    /// The stream task's input queue, which reaches the program.
    pub(super) program_input: mpsc::Sender<TerminalData>,
    pub(super) layout: watch::Receiver<SurfaceLayout>,
    /// Whether the tab shows its terminal, which programs that enable mode 2033 learn.
    pub(super) visibility: watch::Receiver<TerminalVisibility>,
    pub(super) dimensions: watch::Sender<TerminalDimensions>,
    pub(super) replies: mpsc::Sender<TerminalData>,
    pub(super) events: mpsc::Sender<TabTerminalEvent>,
    pub(super) program: watch::Sender<ProgramState>,
    pub(super) frame: FrameSlot,
    pub(super) frame_updates: watch::Sender<()>,
    /// Who answers a plain Ctrl+click, as the current attachment's multiplexer decides.
    pub(super) control_click: watch::Receiver<ControlClickOwner>,
}

impl TerminalThread {
    /// Runs until the stream task drops its output sender, then drops the engine and reports
    /// through `exit`. A panic drops `exit` unsent.
    pub(super) fn spawn(
        self,
        name: String,
        exit: oneshot::Sender<Result<(), TerminalThreadError>>,
    ) -> std::io::Result<()> {
        std::thread::Builder::new().name(name).spawn(move || {
            let result = self.run();
            // The stream task may already have stopped waiting.
            let _ = exit.send(result);
        })?;
        Ok(())
    }

    fn run(mut self) -> Result<(), TerminalThreadError> {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .map_err(TerminalThreadError::Runtime)?;
        let mut engine = TerminalEngine::new(self.engine_options)?;
        engine.set_defaults(&self.settings.borrow_and_update().defaults)?;
        self.apply_visibility(&mut engine)?;
        let result = runtime.block_on(self.serve(&mut engine));
        drop(engine);
        result
    }

    async fn serve(&mut self, engine: &mut TerminalEngine) -> Result<(), TerminalThreadError> {
        let mut frame_pending = true;
        let mut output = AppliedOutput::default();
        let mut layout_open = true;
        let mut visibility_open = true;
        let mut settings_open = true;
        let mut user_input_open = true;
        let mut surface = SurfaceInput::default();
        surface.set_settings(self.settings.borrow().input);
        let mut autoscroll_at: Option<tokio::time::Instant> = None;
        loop {
            if frame_pending {
                frame_pending = !self.publish_frame(engine, &mut output)?;
            }
            let autoscroll_deadline = autoscroll_at.unwrap_or_else(far_future);
            let frame_wake = frame_wake_at(
                frame_pending,
                engine.frame_due().map(tokio::time::Instant::from_std),
                tokio::time::Instant::now(),
            );
            tokio::select! {
                biased;
                // Input first: a flood of output must not delay typing.
                input = self.user_input.recv(), if user_input_open => {
                    let Some(input) = input else {
                        user_input_open = false;
                        continue;
                    };
                    let mut effects = InputEffects::default();
                    surface.set_control_click(*self.control_click.borrow());
                    apply_user_input(engine, &mut surface, input, &mut effects);
                    for _ in 1..USER_INPUT_BATCH_MAX {
                        let Ok(input) = self.user_input.try_recv() else {
                            break;
                        };
                        apply_user_input(engine, &mut surface, input, &mut effects);
                    }
                    let reset = effects.reset;
                    self.deliver(effects).await;
                    if reset {
                        self.handle_events(engine.feed(FULL_RESET));
                    }
                    autoscroll_at = next_autoscroll(&surface, autoscroll_at);
                    frame_pending = true;
                }
                input = self.output.recv() => {
                    let Some(input) = input else {
                        return Ok(());
                    };
                    self.apply_output_batch(engine, input, &mut output);
                    frame_pending = true;
                }
                changed = self.settings.changed(), if settings_open => {
                    settings_open = changed.is_ok();
                    if settings_open {
                        self.apply_settings(engine, &mut surface)?;
                        frame_pending = true;
                    }
                }
                changed = self.layout.changed(), if layout_open => {
                    if changed.is_err() {
                        layout_open = false;
                        continue;
                    }
                    let layout = *self.layout.borrow_and_update();
                    let events = engine.resize(layout)?;
                    self.handle_events(events);
                    self.publish_dimensions(layout);
                    frame_pending = true;
                }
                changed = self.visibility.changed(), if visibility_open => match changed {
                    Ok(()) => self.apply_visibility(engine)?,
                    Err(_) => visibility_open = false,
                },
                () = tokio::time::sleep_until(autoscroll_deadline), if autoscroll_at.is_some() => {
                    if let Err(error) = surface.autoscroll_tick(engine) {
                        tracing::warn!(%error, "scrolling a selection drag failed");
                    }
                    autoscroll_at = surface
                        .autoscrolling()
                        .then(|| autoscroll_deadline + SELECTION_AUTOSCROLL_INTERVAL);
                    frame_pending = true;
                }
                () = tokio::time::sleep_until(frame_wake.unwrap_or_else(far_future)),
                    if frame_wake.is_some() => {
                    frame_pending = true;
                }
            }
        }
    }

    fn apply_settings(
        &mut self,
        engine: &mut TerminalEngine,
        surface: &mut SurfaceInput,
    ) -> Result<(), EngineError> {
        let settings = self.settings.borrow_and_update().clone();
        engine.set_defaults(&settings.defaults)?;
        surface.set_settings(settings.input);
        Ok(())
    }

    /// Tells the engine whether the tab shows, which reports it to a program that asked.
    fn apply_visibility(&mut self, engine: &mut TerminalEngine) -> Result<(), EngineError> {
        let shown = *self.visibility.borrow_and_update() == TerminalVisibility::Shown;
        let events = engine.set_visible(shown)?;
        self.handle_events(events);
        Ok(())
    }

    /// Sends input's program bytes to the stream in order and its events to the window.
    async fn deliver(&self, effects: InputEffects) {
        for chunk in effects.program.chunks(TERMINAL_DATA_BYTES_MAX) {
            let Ok(data) = TerminalData::try_new(bytes::Bytes::copy_from_slice(chunk)) else {
                continue;
            };
            // The stream drains its input queue even while it connects or reattaches, so this
            // waits at most for one send; a source that stopped dropped the queue, which ends the
            // wait.
            if self.program_input.send(data).await.is_err() {
                return;
            }
        }
        for event in effects.events {
            self.publish_event(event);
        }
    }

    /// Feeds `first` and the inputs queued behind it, up to [`OUTPUT_BATCH_MAX`], to the engine
    /// as one batch.
    fn apply_output_batch(
        &mut self,
        engine: &mut TerminalEngine,
        first: EngineInput,
        output: &mut AppliedOutput,
    ) {
        let mut batch = engine.output_batch();
        if self.apply(&mut batch, first) {
            output.applied();
        }
        for _ in 1..OUTPUT_BATCH_MAX {
            let Ok(input) = self.output.try_recv() else {
                break;
            };
            if self.apply(&mut batch, input) {
                output.applied();
            }
        }
    }

    /// Feeds `input` to the batch; returns whether it was the program's output.
    fn apply(&self, batch: &mut OutputBatch<'_>, input: EngineInput) -> bool {
        let (events, output) = match input {
            EngineInput::Output(data) => (batch.feed(data.as_bytes()), true),
            EngineInput::Reset => (batch.feed(FULL_RESET), false),
        };
        self.handle_events(events);
        output
    }

    fn handle_events(&self, events: Vec<TerminalEvent>) {
        for event in events {
            self.handle_event(event);
        }
    }

    fn handle_event(&self, event: TerminalEvent) {
        match event {
            TerminalEvent::Reply(bytes) => self.reply(&bytes),
            TerminalEvent::Bell => self.publish_event(TabTerminalEvent::Bell),
            TerminalEvent::ClipboardWrite(write) => {
                self.publish_event(TabTerminalEvent::Clipboard(ClipboardRequest::Write(write)));
            }
            TerminalEvent::TitleChanged(title) => {
                self.program
                    .send_if_modified(|program| replace_if_changed(&mut program.title, title));
            }
            TerminalEvent::WorkingDirectoryChanged(directory) => {
                self.program.send_if_modified(|program| {
                    replace_if_changed(&mut program.working_directory, Some(directory))
                });
            }
            _ => {}
        }
    }

    /// Queues the engine's answer to a terminal query for the stream without waiting; a stream
    /// that stopped draining loses the answer rather than stalling the terminal.
    fn reply(&self, bytes: &[u8]) {
        for chunk in bytes.chunks(TERMINAL_DATA_BYTES_MAX) {
            let Ok(data) = TerminalData::try_new(bytes::Bytes::copy_from_slice(chunk)) else {
                continue;
            };
            if self.replies.try_send(data).is_err() {
                tracing::warn!("dropped a terminal reply because the stream is not draining");
                return;
            }
        }
    }

    /// Delivers a discrete program event unless the window has stopped draining them.
    fn publish_event(&self, event: TabTerminalEvent) {
        if self.events.try_send(event).is_err() {
            tracing::debug!("dropped a terminal event because the window is not draining");
        }
    }

    fn publish_dimensions(&self, layout: SurfaceLayout) {
        match TerminalDimensions::try_new(
            u32::from(layout.grid.columns()),
            u32::from(layout.grid.rows()),
        ) {
            Ok(dimensions) => {
                self.dimensions
                    .send_if_modified(|current| replace_if_changed(current, dimensions));
            }
            Err(error) => tracing::warn!(%error, "the terminal grid has no stream dimensions"),
        }
    }

    /// Copies changed rows into the shared frame unless the renderer holds it; returns whether
    /// the frame is current. Skipped damage stays in the engine for the next attempt.
    /// The first frame that shows the program's output stamps the slot's `output_published`, and
    /// each frame published outside a render hold shows the output `output` applied.
    fn publish_frame(
        &self,
        engine: &mut TerminalEngine,
        output: &mut AppliedOutput,
    ) -> Result<bool, EngineError> {
        let mut published = match self.frame.frame.try_lock() {
            Ok(published) => published,
            Err(TryLockError::Poisoned(poisoned)) => poisoned.into_inner(),
            Err(TryLockError::WouldBlock) => return Ok(false),
        };
        let changed = engine.update_frame(&mut published.frame)? != FrameDamage::Clean;
        published.undrawn |= changed;
        if !engine.render_held() {
            published.output_sequence = output.sequence;
        }
        if output.progress.frame_published(engine.render_held()) {
            self.frame
                .output_published
                .get_or_init(std::time::Instant::now);
        }
        drop(published);
        if changed {
            self.frame_updates.send_replace(());
        }
        Ok(true)
    }
}

/// The program's output the engine applied: how far it reached the published frame, and how
/// many chunks it applied. The program source hands over one chunk per read of its terminal, so
/// the sequence counts as the reads do.
#[derive(Debug, Default)]
struct AppliedOutput {
    progress: OutputProgress,
    sequence: OutputSequence,
}

impl AppliedOutput {
    fn applied(&mut self) {
        self.progress.applied();
        self.sequence = self.sequence.next();
    }
}

/// How far the program's output has reached the published frame, which the frame slot's
/// `output_published` stamps once.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum OutputProgress {
    #[default]
    None,
    /// The engine applied output that no published frame shows yet.
    Applied,
    Published,
}

impl OutputProgress {
    fn applied(&mut self) {
        if *self == Self::None {
            *self = Self::Applied;
        }
    }

    /// Records a published frame; returns whether it is the first to show the program's output,
    /// which a frame published during a render hold may leave out.
    fn frame_published(&mut self, render_held: bool) -> bool {
        if *self != Self::Applied || render_held {
            return false;
        }
        *self = Self::Published;
        true
    }
}

/// Applies one input; a failure loses that input but keeps the terminal running, as Ghostty logs
/// failed input callbacks.
fn apply_user_input(
    engine: &mut TerminalEngine,
    surface: &mut SurfaceInput,
    input: UserInput,
    effects: &mut InputEffects,
) {
    if let Err(error) = surface.apply(engine, input, effects) {
        tracing::warn!(%error, "applying user input failed");
    }
}

/// When the next selection autoscroll runs: keeps a running timer, starts one when a drag
/// reaches the edge, and stops it otherwise.
fn next_autoscroll(
    surface: &SurfaceInput,
    scheduled: Option<tokio::time::Instant>,
) -> Option<tokio::time::Instant> {
    if !surface.autoscrolling() {
        return None;
    }
    scheduled.or_else(|| Some(tokio::time::Instant::now() + SELECTION_AUTOSCROLL_INTERVAL))
}

/// When the loop publishes a frame without new input: shortly after the renderer held the pending
/// one, or when the engine's next frame is due, such as a playing kitty animation's next frame or
/// the end of a program's render hold, which only a frame update reaches. A frame overdue while
/// the renderer holds the pending one still waits for the retry, since it stays overdue until a
/// frame update succeeds.
fn frame_wake_at(
    frame_pending: bool,
    frame_due: Option<tokio::time::Instant>,
    now: tokio::time::Instant,
) -> Option<tokio::time::Instant> {
    if frame_pending {
        return Some(now + FRAME_RETRY_INTERVAL);
    }
    frame_due
}

/// A deadline for a disabled timer branch, which `select!` evaluates but never polls.
fn far_future() -> tokio::time::Instant {
    tokio::time::Instant::now() + Duration::from_hours(24)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn output_counts_as_published_on_the_first_frame_no_render_hold_keeps_it_from() {
        let mut output = OutputProgress::default();
        assert!(!output.frame_published(false), "no output yet");

        output.applied();
        assert!(!output.frame_published(true));
        assert!(output.frame_published(false));

        output.applied();
        assert!(
            !output.frame_published(false),
            "the first frame showed it already"
        );
        assert_eq!(output, OutputProgress::Published);
    }

    #[test]
    fn a_held_frame_retries_after_its_interval_even_with_a_frame_overdue() {
        let now = tokio::time::Instant::now();
        let overdue = now - Duration::from_millis(5);
        assert_eq!(
            frame_wake_at(true, Some(overdue), now),
            Some(now + FRAME_RETRY_INTERVAL)
        );
        assert_eq!(
            frame_wake_at(true, None, now),
            Some(now + FRAME_RETRY_INTERVAL)
        );
        assert_eq!(frame_wake_at(false, Some(overdue), now), Some(overdue));
        assert_eq!(frame_wake_at(false, None, now), None);
    }
}
