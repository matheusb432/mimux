//! One stream's attachment to a herdr-core session over the API's attach stream, which flips to
//! one of the session's companions and back: Alt+w to its scratch, `scratch-<session>`, and a
//! client's show frame to any of them, such as pwf's terminal UI, `pwf-<session>`.
//!
//! The attachment keeps one [link](link) to the core for its whole life and streams the terminal
//! it shows on an attach channel of that link: keys reach the program as typed, Ctrl+\
//! included, and resizes reach it at once. A flip closes the channel after the keys typed before
//! Alt+w, returns the viewer's modes to their defaults, erases its screen and scrollback, and
//! attaches the other terminal with the scrollback herdr-core keeps for it, so the two histories
//! stay apart. The scratch starts in the folder of the session's foreground program the first
//! time it shows; a tool's companion shows only once it runs, which the tool's RPC sees to. A
//! companion keeps running while hidden; when its program ends, the attachment flips back.
//!
//! A shown attachment sets its terminal's size. A hidden one attaches without claiming the size,
//! holds back its resizes, and passes its viewer's input as automatic input, so it takes the
//! size from no other viewer, and claims it once shown.
//!
//! The attachment asks the viewer's terminal for its colors and cell size, and passes them to
//! herdr-core, which answers its programs' queries with them.
//!
//! The attachment watches the size of the terminal it shows, and [reports](size_reports) it to a
//! program that asked for in-band size reports.
//!
//! Ctrl+Q quits the coding agent in the foreground of the terminal the attachment shows, as the
//! tmux binding does: the attachment types the agent's quit keys in Ctrl+Q's place, and passes
//! Ctrl+Q to any other program.

use std::{
    path::PathBuf,
    sync::{
        Arc, Mutex, MutexGuard, PoisonError, Weak,
        mpsc::{Receiver, SyncSender, sync_channel},
    },
    thread::JoinHandle,
};

use anyhow::Context as _;
use mimux_application::ports::{
    TerminalCompanionControl, TerminalInputFrame, TerminalIo, TerminalOutputReader, TerminalRead,
    TerminalSession, TerminalVisibilityControl, TerminalWorkingDirectory,
    TerminalWorkingDirectoryError,
};
use mimux_models::{
    SessionName,
    agents::AgentHarness,
    files::AbsolutePath,
    terminal::{
        AttachedTerminal, QuitKeyInput, ScratchToggleInput, SessionCompanion, TerminalView,
        TerminalVisibility, dimensions::TerminalDimensions, foreground_agent_from_process_names,
    },
};
use serde_json::{Value, json};
use tokio::sync::{mpsc, watch};

use self::{
    display::{ASK_DISPLAY, DisplayFacts},
    link::{CallError, CoreLink, LinkStreams, ResultHook, StreamEnd},
    size_reports::{SizeReportMode, SizeWatch, size_report},
};
use super::{
    HerdrCore,
    frame::{FrameChannel, FrameKind},
    terminal_name::HerdrTerminalName,
};
use crate::multiplexer::{
    AttachmentRequest, KEYSTROKE_INTERVAL, driver::MultiplexerDriver as _,
    server_start::MultiplexerServerStart,
};

mod display;
mod link;
mod size_reports;
pub(super) mod viewers;

/// Scrollback lines a flip asks herdr-core to paint before the screen, as many as the user's tmux
/// keeps; herdr-core keeps fewer.
const FLIP_HISTORY_LINES: u32 = 10_000;
/// Written before a terminal's paint on a flip or after withheld output: it cancels an escape
/// sequence left unfinished, returns the modes the earlier output may have set to their defaults
/// on both screens, as `hc attach` does when it detaches, leaves the alternate screen, and erases
/// the screen.
const VIEWER_RESET: &[u8] = b"\x18\x1b[?2026l\x1b[?1049h\x1b[=0;1u\x1b[?1049l\x1b[?1047l\x1b[?47l\
\x1b[=0;1u\x1b[>4;0m\x1b[4l\x1b[20l\x1b[?1l\x1b[?5l\x1b[?6l\x1b[?66l\x1b[?67l\x1b[?69l\x1b[?9l\
\x1b[?1000l\x1b[?1001l\x1b[?1002l\x1b[?1003l\x1b[?1004l\x1b[?1005l\x1b[?1006l\x1b[?1015l\
\x1b[?1016l\x1b[?2004l\x1b[?2031l\x1b[?2033l\x1b[?2048l\x1b[?7h\x1b[?25h\x1b[?1007h\x1b[r\
\x1b[0 q\x1b(B\x1b[0m\x1b]104\x1b\\\x1b]110\x1b\\\x1b]111\x1b\\\x1b]112\x1b\\\x1b]22;\x1b\\\
\x1b_Ga=d,d=A,q=2\x1b\\\x1b[H\x1b[2J";
/// Erases the viewer's scrollback, which a flip replaces with the other terminal's.
const SCROLLBACK_ERASE: &[u8] = b"\x1b[3J";
/// Output chunks waiting for the stream bridge; a full relay holds back the link's reader, and
/// with it the credit the core streams on.
const OUTPUT_RELAY_DEPTH: usize = 16;
/// Client input frames waiting to reach the link, as for any PTY.
const INPUT_QUEUE_DEPTH: usize = 32;

/// The terminals one attachment shows.
struct AttachmentTerminals {
    session_name: SessionName,
    session: HerdrTerminalName,
    /// The session's companions, leaving out every one when the session is a companion itself
    /// and each whose name is longer than herdr-core allows; without the scratch, Alt+w reaches
    /// the program.
    companions: Vec<(SessionCompanion, SessionName, HerdrTerminalName)>,
}

impl AttachmentTerminals {
    fn new(session_name: &SessionName) -> anyhow::Result<Self> {
        let session = HerdrTerminalName::try_from(session_name)?;
        let companions = SessionCompanion::ALL
            .into_iter()
            .filter_map(|companion| {
                let name = companion.name_for(session_name)?;
                let terminal = HerdrTerminalName::try_from(&name).ok()?;
                Some((companion, name, terminal))
            })
            .collect();
        Ok(Self {
            session_name: session_name.clone(),
            session,
            companions,
        })
    }

    fn companion(&self, companion: SessionCompanion) -> Option<(&SessionName, &HerdrTerminalName)> {
        self.companions
            .iter()
            .find(|(kept, _, _)| *kept == companion)
            .map(|(_, name, terminal)| (name, terminal))
    }

    fn session_name(&self, attached: AttachedTerminal) -> Option<&SessionName> {
        match attached {
            AttachedTerminal::Session => Some(&self.session_name),
            AttachedTerminal::Companion(companion) => {
                self.companion(companion).map(|(name, _)| name)
            }
        }
    }

    fn terminal(&self, attached: AttachedTerminal) -> Option<&HerdrTerminalName> {
        match attached {
            AttachedTerminal::Session => Some(&self.session),
            AttachedTerminal::Companion(companion) => {
                self.companion(companion).map(|(_, terminal)| terminal)
            }
        }
    }
}

/// The attachment's output, as the stream bridge reads it.
enum Relayed {
    /// Output since a flip; the relay drops output of flips before the latest.
    Output {
        flip: u64,
        bytes: Vec<u8>,
    },
    Resize {
        flip: u64,
        size: TerminalDimensions,
    },
    /// The link ended while the terminal may live on, so the viewer attaches again.
    Lost,
}

/// The attachment's output, across flips: it ends once its terminal finishes, and fails once the
/// link to the core is lost.
struct RelayReader {
    chunks: Receiver<Relayed>,
    flip: u64,
    pending: Vec<u8>,
    offset: usize,
}

impl TerminalOutputReader for RelayReader {
    fn read_output(&mut self, buffer: &mut [u8]) -> std::io::Result<TerminalRead> {
        while self.offset == self.pending.len() {
            let Ok(chunk) = self.chunks.recv() else {
                return Ok(TerminalRead::Bytes(0));
            };
            let (flip, bytes) = match chunk {
                Relayed::Output { flip, bytes } => (flip, bytes),
                Relayed::Resize { flip, .. } if flip < self.flip => continue,
                Relayed::Resize { flip, size } => {
                    self.flip = flip;
                    return Ok(TerminalRead::Resize(size));
                }
                Relayed::Lost => {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::ConnectionAborted,
                        "the link to herdr-core ended",
                    ));
                }
            };
            if flip < self.flip {
                continue;
            }
            self.flip = flip;
            self.pending = bytes;
            self.offset = 0;
        }
        let count = buffer.len().min(self.pending.len() - self.offset);
        buffer[..count].copy_from_slice(&self.pending[self.offset..self.offset + count]);
        self.offset += count;
        Ok(TerminalRead::Bytes(count))
    }
}

/// How the attachment's output ends.
#[derive(Clone, Copy, Debug)]
enum OutputEnd {
    /// The session's terminal finished.
    Ended,
    /// The link ended, or the session's terminal waits for a new shell.
    Lost,
}

/// Serializes flips; locked for a whole flip, before `stream` whenever both are.
struct FlipState {
    stopping: bool,
}

/// What the link's reader, input, resizes, and flips share, locked only briefly, and never while
/// waiting on the link or the relay.
struct StreamState {
    /// The terminal `channel` shows.
    attached: AttachedTerminal,
    /// The attach channel of the terminal the attachment shows; none during a flip and once the
    /// output ended.
    channel: Option<FrameChannel>,
    /// The core sends ordered size changes and replacement paints to observers.
    observer: Option<FrameChannel>,
    images: super::virtual_images::Viewer,
    /// Whether `channel` takes automatic input.
    automatic_input: bool,
    /// Counts flips, so output of a channel a flip replaced is dropped.
    flip: u64,
    /// Feeds the attachment's output until it ends.
    relay: Option<SyncSender<Relayed>>,
    dimensions: TerminalDimensions,
    channel_size: TerminalDimensions,
    visibility: TerminalVisibility,
    /// Whether the viewer takes no output, so no channel is open until it does.
    withheld: bool,
    display: DisplayFacts,
    /// Follows the size of the terminal the attachment shows or attaches.
    size_watch: Option<SizeWatch>,
    /// Whether `channel`'s program asked for size reports.
    size_report_mode: SizeReportMode,
    /// Flips back from a companion whose program ended, which run off the link's reader.
    returns: Vec<JoinHandle<()>>,
}

impl StreamState {
    fn take_channels(&mut self) -> [Option<FrameChannel>; 2] {
        [self.observer.take(), self.channel.take()]
    }
}

struct Shared {
    me: Weak<Shared>,
    driver: HerdrCore,
    home: PathBuf,
    server_start: MultiplexerServerStart,
    terminals: AttachmentTerminals,
    link: Arc<CoreLink>,
    /// The terminal the attachment shows, which changes as an attach's result arrives, before
    /// the reader relays the new terminal's paint.
    shown: watch::Sender<AttachedTerminal>,
    phone: bool,
    grid: Mutex<()>,
    flips: Mutex<FlipState>,
    stream: Mutex<StreamState>,
}

impl Shared {
    fn flips(&self) -> MutexGuard<'_, FlipState> {
        self.flips.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn stream(&self) -> MutexGuard<'_, StreamState> {
        self.stream.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Starts the session's scratch companion in the folder of the session's foreground program,
    /// unless it runs.
    fn ensure_scratch(&self) -> anyhow::Result<()> {
        let (companion, terminal) = self
            .terminals
            .companion(SessionCompanion::Scratch)
            .context("the session has no scratch companion")?;
        if self
            .driver
            .session_exists(companion)
            .map_err(anyhow::Error::msg)?
        {
            return Ok(());
        }
        let directory = self
            .driver
            .session_working_directory(&self.terminals.session_name)
            .map_or_else(
                |error| {
                    tracing::warn!(
                        session = %self.terminals.session_name,
                        error = format!("{error:#}"),
                        "the scratch starts in the home folder: the session's folder is unknown"
                    );
                    self.home.clone()
                },
                |directory| directory.as_path().to_path_buf(),
            );
        self.driver.prepare_terminal_start();
        let Err(failure) = self
            .driver
            .start_terminal(self.server_start, terminal, &directory)
        else {
            return Ok(());
        };
        // Another attachment of the session may have started it meanwhile.
        if self
            .driver
            .session_exists(companion)
            .map_err(anyhow::Error::msg)?
        {
            return Ok(());
        }
        anyhow::bail!("herdr-core failed to start the scratch: {failure}")
    }

    /// Fails unless `companion`, which no flip starts, runs.
    fn ensure_running(&self, companion: SessionCompanion) -> anyhow::Result<()> {
        let (name, _) = self
            .terminals
            .companion(companion)
            .with_context(|| format!("the session has no {companion} companion"))?;
        anyhow::ensure!(
            self.driver
                .session_exists(name)
                .map_err(anyhow::Error::msg)?,
            "{name} does not run"
        );
        Ok(())
    }

    /// Relays `bytes` as output of the latest flip, unless the output ended.
    fn relay(&self, bytes: Vec<u8>) {
        let (relay, flip) = {
            let stream = self.stream();
            (stream.relay.clone(), stream.flip)
        };
        if let Some(relay) = relay {
            let _ = relay.send(Relayed::Output { flip, bytes });
        }
    }

    /// Attaches `attached`'s terminal, painting `history` lines of its scrollback first.
    fn attach(&self, attached: AttachedTerminal, history: u32) -> Result<(), CallError> {
        let terminal = self
            .terminals
            .terminal(attached)
            .ok_or_else(|| CallError::Refused(format!("the session keeps no {attached:?}")))?;
        // Watched before the attach, so no change of size goes unseen.
        self.watch_size(terminal)?;
        let (dimensions, visibility, display) = {
            let stream = self.stream();
            (stream.dimensions, stream.visibility, stream.display.clone())
        };
        let phone = self.phone_size(terminal);
        let dimensions = phone.unwrap_or(dimensions);
        let observe = self.link.resize_notifications();
        let params = json!({
            "terminal": terminal.as_str(),
            "cols": dimensions.columns(),
            "rows": dimensions.rows(),
            "history": if observe { 0 } else { history },
            "display": display,
            // Attaching a desktop behind a phone must not reflow the program.
            "resumed": visibility == TerminalVisibility::Hidden || phone.is_some(),
        });
        let me = self.me.clone();
        let takes_automatic_input = self.link.takes_automatic_input();
        let on_result: ResultHook = Box::new(move |result: &Value| {
            if let Some(shared) = me.upgrade() {
                shared.attached(attached, result, takes_automatic_input, dimensions);
            }
        });
        self.link
            .call("terminal.attach", &params, Some(on_result))?;
        let channel = self.stream().channel.ok_or_else(|| {
            CallError::Refused("herdr-core attached without naming a channel".to_owned())
        })?;
        self.sync_grid(channel, visibility == TerminalVisibility::Hidden);
        if observe {
            self.observe(terminal, dimensions, history)?;
        }
        Ok(())
    }

    /// The interactive channel takes input and claims the grid. An observer on the same link
    /// paints that grid, including when another viewer takes it.
    fn observe(
        &self,
        terminal: &HerdrTerminalName,
        dimensions: TerminalDimensions,
        history: u32,
    ) -> Result<(), CallError> {
        let me = self.me.clone();
        let on_result: ResultHook = Box::new(move |result| {
            if let Some(shared) = me.upgrade() {
                let mut stream = shared.stream();
                stream.observer = FrameChannel::from_reply(result);
                // The two channels can split an upload at different byte offsets.
                stream.images = shared.driver.images.viewer(result);
            }
        });
        let result = self.link.call(
            "terminal.attach",
            &json!({
                "terminal": terminal.as_str(),
                "cols": dimensions.columns(),
                "rows": dimensions.rows(),
                "history": history,
                "observe": true,
                "resize_notifications": true,
            }),
            Some(on_result),
        )?;
        FrameChannel::from_reply(&result).ok_or_else(|| {
            CallError::Refused("herdr-core returned no observer channel".to_owned())
        })?;
        Ok(())
    }

    /// Follows the size of `terminal` instead of the terminal followed before.
    fn watch_size(&self, terminal: &HerdrTerminalName) -> Result<(), CallError> {
        let me = self.me.clone();
        // Runs before the reader reads the subscription's first events.
        let on_result: ResultHook = Box::new(move |result: &Value| {
            let Some(shared) = me.upgrade() else {
                return;
            };
            let watch = SizeWatch::from_subscription(result);
            if watch.is_none() {
                tracing::warn!("herdr-core answered a size subscription with no snapshot");
            }
            let replaced = std::mem::replace(&mut shared.stream().size_watch, watch);
            if let Some(replaced) = replaced {
                let _ = shared.link.send(replaced.channel(), FrameKind::Close, &[]);
            }
        });
        self.link
            .call(
                "events.subscribe",
                &json!({ "terminal": terminal.as_str() }),
                Some(on_result),
            )
            .map(|_| ())
    }

    /// Streams the attach channel `result` names, which shows `attached`, from here on.
    fn attached(
        &self,
        attached: AttachedTerminal,
        result: &Value,
        takes_automatic_input: bool,
        dimensions: TerminalDimensions,
    ) {
        let channel = FrameChannel::from_reply(result);
        {
            let mut stream = self.stream();
            stream.channel = channel;
            if channel.is_none() {
                return;
            }
            stream.images = self.driver.images.viewer(result);
            stream.attached = attached;
            stream.channel_size = dimensions;
            stream.size_report_mode = SizeReportMode::default();
            stream.automatic_input = takes_automatic_input && result["automatic_input"] == true;
        }
        self.shown
            .send_if_modified(|shown| std::mem::replace(shown, attached) != attached);
    }

    /// Sends the viewer's size, which makes the attachment the one whose size the terminal takes.
    fn send_size(&self, channel: FrameChannel, dimensions: TerminalDimensions) {
        let size = [
            dimensions.columns().to_le_bytes(),
            dimensions.rows().to_le_bytes(),
        ]
        .concat();
        if let Err(error) = self.link.send(channel, FrameKind::Resize, &size) {
            tracing::debug!(
                error = format!("{error:#}"),
                "herdr-core resize did not reach the core"
            );
        }
    }

    /// Reads `bytes` when `channel` carries the watched terminal's events, and returns whether
    /// its size changed.
    fn receive_size_events(&self, channel: FrameChannel, bytes: &[u8]) -> Option<bool> {
        self.stream()
            .size_watch
            .as_mut()
            .filter(|watch| watch.channel() == channel)
            .map(|watch| watch.receive(bytes))
    }

    /// Reports the terminal's size to its program, when the program asked for reports.
    fn report_size(&self) {
        let (channel, kind, report) = {
            let stream = self.stream();
            let (Some(channel), Some(size)) = (
                stream.channel,
                stream.size_watch.as_ref().and_then(SizeWatch::size),
            ) else {
                return;
            };
            if !stream.size_report_mode.is_enabled() {
                return;
            }
            let kind = if stream.automatic_input {
                FrameKind::AutomaticInput
            } else if stream.visibility == TerminalVisibility::Shown {
                FrameKind::Data
            } else {
                // As typing, the report would claim the size for a hidden viewer.
                return;
            };
            (channel, kind, size_report(size, stream.display.cell()))
        };
        if let Err(error) = self.link.send(channel, kind, &report) {
            tracing::debug!(
                error = format!("{error:#}"),
                "herdr-core size report did not reach the core"
            );
        }
    }

    /// Ends the attachment's output.
    fn end_output(&self, end: OutputEnd) {
        let relay = {
            let mut stream = self.stream();
            stream.channel = None;
            stream.relay.take()
        };
        if let (Some(relay), OutputEnd::Lost) = (relay, end) {
            let _ = relay.send(Relayed::Lost);
        }
    }

    /// Takes the viewer's replies to [`ASK_DISPLAY`] out of `frame` and passes what they
    /// changed to the core; returns the rest, or none when nothing is left.
    fn take_display_replies(&self, frame: Vec<u8>) -> Option<Vec<u8>> {
        if !frame.contains(&0x1b) {
            return Some(frame);
        }
        let (rest, changed) = {
            let mut stream = self.stream();
            let before = stream.display.clone();
            let rest = stream.display.take_replies(&frame);
            let changed = (stream.display != before)
                .then(|| {
                    stream
                        .channel
                        .map(|channel| (channel, stream.display.clone()))
                })
                .flatten();
            (rest, changed)
        };
        if let Some((channel, facts)) = changed {
            match serde_json::to_vec(&facts) {
                Ok(facts) => {
                    let _ = self.link.send(channel, FrameKind::Facts, &facts);
                }
                Err(error) => tracing::warn!(%error, "herdr-core display facts did not encode"),
            }
        }
        (!rest.is_empty()).then_some(rest)
    }

    /// Sends a viewer's input to the shown terminal; between flips, it is dropped.
    fn send_input(&self, frame: &[u8], automatic: bool) {
        let (channel, kind) = {
            let stream = self.stream();
            // A hidden viewer's input answers queries rather than typing, so it claims no size.
            let kind = if (automatic || stream.visibility == TerminalVisibility::Hidden)
                && stream.automatic_input
            {
                FrameKind::AutomaticInput
            } else {
                FrameKind::Data
            };
            (stream.channel, kind)
        };
        let Some(channel) = channel else { return };
        if kind == FrameKind::Data {
            self.sync_grid(channel, false);
        }
        if let Err(error) = self.link.send(channel, kind, frame) {
            tracing::debug!(
                error = format!("{error:#}"),
                "herdr-core input did not reach the core"
            );
        }
    }
}

impl LinkStreams for Shared {
    fn data(&self, channel: FrameChannel, bytes: Vec<u8>) {
        if let Some(resized) = self.receive_size_events(channel, &bytes) {
            if resized {
                self.report_size();
            }
            return;
        }
        let (relay, flip, reports_size, bytes) = {
            let mut stream = self.stream();
            let output = if self.link.resize_notifications() {
                stream.observer
            } else {
                stream.channel
            };
            if output.is_none() && stream.channel == Some(channel) {
                stream.images.before_paint(&bytes);
            }
            if output != Some(channel) {
                return;
            }
            let reports_size = stream.size_report_mode.observe(&bytes);
            let bytes = stream.images.output(bytes);
            (stream.relay.clone(), stream.flip, reports_size, bytes)
        };
        if reports_size {
            self.report_size();
        }
        if let Some(relay) = relay {
            let _ = relay.send(Relayed::Output { flip, bytes });
        }
    }

    fn resized(&self, channel: FrameChannel, size: TerminalDimensions) {
        let (relay, flip) = {
            let stream = self.stream();
            if stream.observer != Some(channel) {
                return;
            }
            (stream.relay.clone(), stream.flip)
        };
        if let Some(relay) = relay {
            let _ = relay.send(Relayed::Resize { flip, size });
        }
    }

    fn closed(&self, channel: FrameChannel, end: StreamEnd) {
        let (attached, flip) = {
            let mut stream = self.stream();
            stream
                .size_watch
                .take_if(|watch| watch.channel() == channel);
            // The observer may still have the program's final output queued.
            if stream.observer.or(stream.channel) != Some(channel) {
                return;
            }
            stream.observer = None;
            stream.channel = None;
            (stream.attached, stream.flip)
        };
        tracing::debug!(session = %self.terminals.session_name, ?attached, ?end, "herdr-core closed the attach stream");
        match (attached, end) {
            (AttachedTerminal::Session, StreamEnd::Finished { .. }) => {
                self.end_output(OutputEnd::Ended);
            }
            (AttachedTerminal::Session, StreamEnd::Interrupted { .. } | StreamEnd::Unexplained) => {
                self.end_output(OutputEnd::Lost);
            }
            (AttachedTerminal::Companion(_), _) => {
                let Some(shared) = self.me.upgrade() else {
                    return;
                };
                // A flip waits on the link's reader for its attach, so it runs elsewhere.
                let returning = std::thread::Builder::new()
                    .name("herdr-core companion return".to_owned())
                    .spawn(move || return_from_companion(&shared, flip));
                match returning {
                    Ok(returning) => {
                        let mut stream = self.stream();
                        stream.returns.retain(|returning| !returning.is_finished());
                        stream.returns.push(returning);
                    }
                    Err(error) => {
                        tracing::warn!(%error, "herdr-core companion return failed to start");
                        self.end_output(OutputEnd::Lost);
                    }
                }
            }
        }
    }

    fn lost(&self) {
        tracing::info!(session = %self.terminals.session_name, "the link to herdr-core ended");
        self.end_output(OutputEnd::Lost);
    }
}

/// Shows the session again once the companion shown since flip `flip` closed, unless a later flip
/// replaced it or the attachment stops.
fn return_from_companion(shared: &Arc<Shared>, flip: u64) {
    let flips = shared.flips();
    if flips.stopping {
        return;
    }
    {
        let stream = shared.stream();
        if stream.flip != flip || stream.relay.is_none() {
            return;
        }
    }
    flip_to(shared, AttachedTerminal::Session);
}

/// Closes the shown terminal's channel and shows `attached` in its place; the caller holds the
/// flip lock.
fn flip_to(shared: &Shared, attached: AttachedTerminal) {
    let ready = match attached {
        AttachedTerminal::Session => Ok(()),
        AttachedTerminal::Companion(SessionCompanion::Scratch) => shared.ensure_scratch(),
        AttachedTerminal::Companion(companion @ SessionCompanion::Tool(_)) => {
            shared.ensure_running(companion)
        }
    };
    if let Err(error) = ready {
        tracing::warn!(
            session = %shared.terminals.session_name,
            ?attached,
            error = format!("{error:#}"),
            "herdr-core companion cannot show"
        );
        return;
    }
    let replaced = {
        let mut stream = shared.stream();
        if stream.relay.is_none() {
            return;
        }
        stream.flip += 1;
        stream.take_channels()
    };
    if shared.stream().visibility == TerminalVisibility::Shown {
        shared.release_phone_grid();
    }
    // The core reads frames in order, so the keys typed before the flip reach their terminal.
    for channel in replaced.into_iter().flatten() {
        let _ = shared.link.send(channel, FrameKind::Close, &[]);
    }
    shared.relay([VIEWER_RESET, SCROLLBACK_ERASE].concat());
    match shared.attach(attached, FLIP_HISTORY_LINES) {
        Ok(()) => {}
        Err(CallError::Refused(refusal)) => {
            tracing::warn!(
                session = %shared.terminals.session_name,
                ?attached,
                %refusal,
                "herdr-core attach failed"
            );
            recover_refused(shared, attached);
        }
        Err(CallError::Lost) => shared.end_output(OutputEnd::Lost),
    }
}

/// Follows a refused attach of `attached`: a companion gives way to the session, and a session
/// that refuses has ended.
fn recover_refused(shared: &Shared, attached: AttachedTerminal) {
    match attached {
        AttachedTerminal::Companion(_) => flip_to(shared, AttachedTerminal::Session),
        AttachedTerminal::Session => shared.end_output(OutputEnd::Ended),
    }
}

/// Shows the terminal `choose` picks from the shown one, unless the attachment stops, its output
/// ended, or it already shows that terminal.
fn flip_from_shown(shared: &Shared, choose: impl FnOnce(AttachedTerminal) -> AttachedTerminal) {
    let flips = shared.flips();
    if flips.stopping {
        return;
    }
    let attached = {
        let stream = shared.stream();
        if stream.relay.is_none() || stream.withheld {
            return;
        }
        let attached = choose(stream.attached);
        if attached == stream.attached {
            return;
        }
        attached
    };
    flip_to(shared, attached);
}

/// The coding agent in the foreground of the terminal the attachment shows, or none when none
/// runs there or its processes are unknown.
fn shown_foreground_agent(shared: &Shared) -> Option<AgentHarness> {
    let attached = shared.stream().attached;
    let terminal = shared.terminals.terminal(attached)?;
    match shared.driver.foreground_process_names(terminal) {
        Ok(names) => foreground_agent_from_process_names(names.iter().map(String::as_str)),
        Err(error) => {
            tracing::warn!(
                terminal = terminal.as_str(),
                error = format!("{error:#}"),
                "Ctrl+Q reaches the program: its terminal's foreground is unknown"
            );
            None
        }
    }
}

/// Sends each keystroke in a frame of its own, [`KEYSTROKE_INTERVAL`] after the one before, so a
/// program reads them as separate keys.
fn type_keystrokes(shared: &Shared, keystrokes: Vec<Vec<u8>>) {
    for (index, keystroke) in keystrokes.into_iter().enumerate() {
        if index > 0 {
            std::thread::sleep(KEYSTROKE_INTERVAL);
        }
        shared.send_input(&keystroke, false);
    }
}

fn forward_input(mut input: mpsc::Receiver<TerminalInputFrame>, shared: &Shared) {
    // Whether the program received the latest Ctrl+Q, and so receives its release.
    let mut quit_key_reached_program = false;
    while let Some(frame) = input.blocking_recv() {
        let frame = match frame {
            TerminalInputFrame::Typed(frame) => frame,
            TerminalInputFrame::Automatic(frame) => {
                if let Some(frame) = shared.take_display_replies(frame) {
                    shared.send_input(&frame, true);
                }
                continue;
            }
        };
        let Some(frame) = shared.take_display_replies(frame) else {
            continue;
        };
        if shared
            .terminals
            .companion(SessionCompanion::Scratch)
            .is_some()
        {
            match ScratchToggleInput::from_frame(&frame) {
                ScratchToggleInput::Toggle => {
                    flip_from_shown(shared, AttachedTerminal::toggled);
                    continue;
                }
                ScratchToggleInput::Release => continue,
                ScratchToggleInput::Other => {}
            }
        }
        match QuitKeyInput::from_frame(&frame) {
            QuitKeyInput::Press(press) => {
                if let Some(agent) = shown_foreground_agent(shared) {
                    quit_key_reached_program = false;
                    type_keystrokes(shared, press.agent_quit_keystrokes(agent));
                    continue;
                }
                quit_key_reached_program = true;
            }
            QuitKeyInput::Release if !quit_key_reached_program => continue,
            QuitKeyInput::Release | QuitKeyInput::Other => {}
        }
        shared.send_input(&frame, false);
    }
}

/// A herdr-core session's attachment for one stream.
pub(super) struct HerdrCoreAttachment {
    shared: Arc<Shared>,
    io: Option<TerminalIo>,
    shown: watch::Receiver<AttachedTerminal>,
    input_thread: Option<JoinHandle<()>>,
}

impl HerdrCoreAttachment {
    /// Attaches the request's session, painting its current screen.
    pub(super) fn open(
        driver: &HerdrCore,
        request: &AttachmentRequest<'_>,
    ) -> anyhow::Result<Self> {
        let terminals = AttachmentTerminals::new(request.session_name)?;
        let link = CoreLink::open(driver)?;
        let (relay, chunks) = sync_channel(OUTPUT_RELAY_DEPTH);
        let (shown_sender, shown) = watch::channel(AttachedTerminal::Session);
        let shared = Arc::new_cyclic(|me| Shared {
            me: me.clone(),
            driver: driver.clone(),
            home: request.home.to_path_buf(),
            server_start: request.server_start,
            terminals,
            link: Arc::clone(&link),
            shown: shown_sender,
            phone: request.viewer.phone,
            grid: Mutex::new(()),
            flips: Mutex::new(FlipState { stopping: false }),
            stream: Mutex::new(StreamState {
                attached: AttachedTerminal::Session,
                channel: None,
                observer: None,
                images: super::virtual_images::Viewer::default(),
                automatic_input: false,
                flip: 0,
                relay: Some(relay),
                dimensions: request.dimensions,
                channel_size: request.dimensions,
                visibility: request.viewer.visibility,
                withheld: false,
                display: DisplayFacts::default(),
                size_watch: None,
                size_report_mode: SizeReportMode::default(),
                returns: Vec::new(),
            }),
        });
        driver.viewers.register(&shared);
        let streams: Weak<Shared> = Arc::downgrade(&shared);
        link.serve(streams);
        let (input, input_receiver) = mpsc::channel(INPUT_QUEUE_DEPTH);
        let input_shared = Arc::clone(&shared);
        let input_thread = std::thread::Builder::new()
            .name("herdr-core attach input".to_owned())
            .spawn(move || forward_input(input_receiver, &input_shared));
        let input_thread = match input_thread {
            Ok(input_thread) => input_thread,
            Err(error) => {
                link.close();
                return Err(error.into());
            }
        };
        let reader = RelayReader {
            chunks,
            flip: 0,
            pending: Vec::new(),
            offset: 0,
        };
        let mut attachment = Self {
            shared,
            io: Some(TerminalIo::from_stream(Box::new(reader), input)),
            shown,
            input_thread: Some(input_thread),
        };
        attachment.shared.relay(ASK_DISPLAY.to_vec());
        let attached = {
            let _flips = attachment.shared.flips();
            attachment.shared.attach(AttachedTerminal::Session, 0)
        };
        if let Err(error) = attached {
            attachment.stop();
            return Err(anyhow::Error::new(error).context(format!(
                "attaching herdr-core terminal {}",
                attachment.shared.terminals.session.as_str()
            )));
        }
        Ok(attachment)
    }

    /// Ends the link and the attachment's output; the input thread ends once every input sender
    /// is gone.
    fn stop(&mut self) {
        // An unclaimed reader would leave the link's reader waiting on a full relay, and an
        // unclaimed input sender would keep the input queue open.
        self.io = None;
        let previous = {
            let mut stream = self.shared.stream();
            stream.relay = None;
            stream.channel = None;
            std::mem::replace(&mut stream.visibility, TerminalVisibility::Hidden)
        };
        if previous == TerminalVisibility::Shown {
            self.shared.release_phone_grid();
        }
        // Calls waiting on the link fail once it closes, which ends a flip under way.
        self.shared.link.close();
        self.shared.flips().stopping = true;
        let returns = std::mem::take(&mut self.shared.stream().returns);
        for returning in returns {
            let _ = returning.join();
        }
    }
}

impl Drop for HerdrCoreAttachment {
    fn drop(&mut self) {
        self.stop();
    }
}

impl TerminalSession for HerdrCoreAttachment {
    fn take_io(&mut self) -> Option<TerminalIo> {
        self.io.take()
    }

    fn working_directory(&self) -> Arc<dyn TerminalWorkingDirectory> {
        Arc::new(AttachedWorkingDirectory {
            shared: Arc::clone(&self.shared),
            shown: self.shown.clone(),
        })
    }

    fn visibility_control(&self) -> Arc<dyn TerminalVisibilityControl> {
        Arc::new(AttachmentVisibility {
            shared: Arc::clone(&self.shared),
        })
    }

    fn attached_terminal(&self) -> Option<watch::Receiver<AttachedTerminal>> {
        Some(self.shown.clone())
    }

    fn companion_control(&self) -> Option<Arc<dyn TerminalCompanionControl>> {
        Some(Arc::new(AttachmentCompanions {
            shared: Arc::clone(&self.shared),
        }))
    }

    fn resize(&self, dimensions: TerminalDimensions) -> anyhow::Result<()> {
        let channel = {
            let mut stream = self.shared.stream();
            stream.dimensions = dimensions;
            stream
                .channel
                .filter(|_| stream.visibility == TerminalVisibility::Shown)
        };
        if let Some(channel) = channel {
            self.shared.sync_grid(channel, true);
        }
        Ok(())
    }

    fn shutdown(mut self: Box<Self>) {
        self.stop();
        // The bridge drops its input sender before shutting down, which closes the queue.
        if let Some(input_thread) = self.input_thread.take() {
            let _ = input_thread.join();
        }
    }
}

/// Lets a hidden attachment leave its terminal's size to shown ones, and a withheld one keep its
/// channel, and with it the terminal's size, until a later view attaches its terminal again with
/// its current screen.
struct AttachmentVisibility {
    shared: Arc<Shared>,
}

/// What a view change does to the attachment's channel.
enum ChannelChange {
    Reopen(AttachedTerminal, [Option<FrameChannel>; 2]),
    Keep(Option<FrameChannel>),
}

impl TerminalVisibilityControl for AttachmentVisibility {
    fn set_view(&self, view: TerminalView) -> anyhow::Result<()> {
        let shared = &self.shared;
        let flips = shared.flips();
        let previous;
        let change = {
            let mut stream = shared.stream();
            previous = std::mem::replace(&mut stream.visibility, view.visibility());
            let withheld = view == TerminalView::Withheld;
            let was_withheld = std::mem::replace(&mut stream.withheld, withheld);
            match (withheld, was_withheld) {
                _ if stream.relay.is_none() || flips.stopping => return Ok(()),
                // The channel stays open, so the terminal keeps this viewer's size instead of
                // herdr-core's unattended one; the bridge drops its output until the view returns.
                (true, false) => ChannelChange::Keep(None),
                (false, true) => {
                    // Output the core sent before the reattach belongs to an earlier flip.
                    stream.flip += 1;
                    ChannelChange::Reopen(stream.attached, stream.take_channels())
                }
                _ => ChannelChange::Keep(stream.channel.filter(|_| view == TerminalView::Shown)),
            }
        };
        if previous == TerminalVisibility::Shown && view.visibility() == TerminalVisibility::Hidden
        {
            shared.release_phone_grid();
        }
        match change {
            ChannelChange::Reopen(attached, previous) => {
                shared.relay(VIEWER_RESET.to_vec());
                let attaching = shared.attach(attached, 0);
                // Closed only once the new channel holds the size, so the terminal never resizes.
                for previous in previous.into_iter().flatten() {
                    let _ = shared.link.send(previous, FrameKind::Close, &[]);
                }
                match attaching {
                    Ok(()) => {}
                    Err(CallError::Refused(refusal)) => {
                        tracing::info!(
                            session = %shared.terminals.session_name,
                            ?attached,
                            %refusal,
                            "herdr-core attach after withheld output failed"
                        );
                        recover_refused(shared, attached);
                    }
                    Err(CallError::Lost) => shared.end_output(OutputEnd::Lost),
                }
                if view == TerminalView::Shown {
                    shared.relay(ASK_DISPLAY.to_vec());
                }
            }
            ChannelChange::Keep(Some(channel)) => {
                shared.sync_grid(channel, true);
                // The viewer's colors may have changed while it showed something else.
                shared.relay(ASK_DISPLAY.to_vec());
            }
            ChannelChange::Keep(None) => {}
        }
        drop(flips);
        Ok(())
    }

    fn repaints_withheld_output(&self) -> bool {
        true
    }

    /// Closes the attachment's channel and attaches its terminal again, which paints its current
    /// screen.
    fn repaint(&self) -> anyhow::Result<()> {
        self.set_view(TerminalView::Withheld)?;
        self.set_view(TerminalView::Hidden)
    }
}

/// Shows the terminals a client's show frames name.
struct AttachmentCompanions {
    shared: Arc<Shared>,
}

impl TerminalCompanionControl for AttachmentCompanions {
    fn show(&self, attached: AttachedTerminal) -> anyhow::Result<()> {
        flip_from_shown(&self.shared, |_| attached);
        Ok(())
    }
}

/// The folder of the foreground program of the terminal the attachment shows.
struct AttachedWorkingDirectory {
    shared: Arc<Shared>,
    shown: watch::Receiver<AttachedTerminal>,
}

impl TerminalWorkingDirectory for AttachedWorkingDirectory {
    fn current_directory(&self) -> Result<AbsolutePath, TerminalWorkingDirectoryError> {
        let attached = *self.shown.borrow();
        let session_name = self
            .shared
            .terminals
            .session_name(attached)
            .ok_or(TerminalWorkingDirectoryError::Unavailable)?;
        self.shared
            .driver
            .session_working_directory(session_name)
            .map_err(TerminalWorkingDirectoryError::Inspection)
    }
}

#[cfg(test)]
mod tests {
    use std::io::Read as _;

    use mimux_application::ports::TerminalReader;

    use super::{RelayReader, Relayed};

    fn reader(chunks: Vec<Relayed>) -> TerminalReader {
        let (relay, receiver) = std::sync::mpsc::sync_channel(chunks.len());
        for chunk in chunks {
            relay.send(chunk).unwrap();
        }
        TerminalReader::Stream(Box::new(RelayReader {
            chunks: receiver,
            flip: 0,
            pending: Vec::new(),
            offset: 0,
        }))
    }

    fn output(flip: u64, bytes: &[u8]) -> Relayed {
        Relayed::Output {
            flip,
            bytes: bytes.to_vec(),
        }
    }

    #[test]
    fn the_relay_drops_output_from_terminals_before_the_latest_flip() {
        let mut reader = reader(vec![
            output(0, b"session "),
            output(1, b"[reset]"),
            output(0, b"late session"),
            output(1, b" scratch"),
        ]);

        let mut output = String::new();
        reader.read_to_string(&mut output).unwrap();

        assert_eq!(output, "session [reset] scratch");
    }

    #[test]
    fn a_lost_link_fails_the_output_after_what_came_before() {
        let mut reader = reader(vec![output(0, b"screen"), Relayed::Lost]);

        let mut output = Vec::new();
        let error = reader.read_to_end(&mut output).unwrap_err();

        assert_eq!(output, b"screen");
        assert_eq!(error.kind(), std::io::ErrorKind::ConnectionAborted);
    }
}
