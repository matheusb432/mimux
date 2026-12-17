//! Long-lived terminal byte and event pumps.

use std::{
    io::Write as _,
    path::{Path, PathBuf},
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

use futures_util::StreamExt;
use mimux_application::{
    ports::{
        TerminalCompanionControl, TerminalInput, TerminalInputFrame, TerminalOutputReader,
        TerminalRead, TerminalReader, TerminalSession, TerminalVisibilityControl,
        TerminalWorkingDirectory,
    },
    terminal::quick_read::TerminalQuickReadUpdates,
};
use mimux_infra::pty::{ChildSpec, PtyProcess};
use mimux_models::RecentFiles;
use mimux_wire::terminal::{
    AttachedTerminal, DecodeTerminalFrameError, TerminalClientFrame, TerminalData,
    TerminalDimensions, TerminalOutputCadence, TerminalRecentFilesUpdate, TerminalServerFrame,
    TerminalServerFrameEncoder, TerminalView, decode_terminal_client_frame,
    encode_terminal_server_frame, quick_read::TerminalQuickReadIngestor,
};
use tokio::sync::{mpsc::Sender, watch};
use tokio_util::sync::CancellationToken;

use crate::{
    recent_files::{DetectionCandidates, DetectionWorker, RecentFileBridge},
    state::StreamState,
    webtransport::{StreamSocket, StreamWriter, reset_stream},
};

pub(crate) mod limits;
mod output;

use output::{OutputGate, OutputPolicy, forward_output};

pub const ECHO_TERM: &str = "__mimux_echo__";

pub(crate) const PICK_CAPTURE_LABEL: &str = "pick";

pub(crate) fn open_echo_session(
    state: &StreamState,
    dimensions: mimux_wire::terminal::TerminalDimensions,
) -> anyhow::Result<Box<dyn TerminalSession>> {
    let spec = ChildSpec {
        program: "cat".to_owned(),
        args: Vec::new(),
    };
    PtyProcess::spawn_raw(&spec, &state.cwd, dimensions)
        .map(|session| Box::new(session) as Box<dyn TerminalSession>)
}

fn capture_path(directory: &Path, label: &str, millis: u128) -> PathBuf {
    let safe: String = label
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || character == '-' || character == '_' {
                character
            } else {
                '_'
            }
        })
        .collect();
    directory.join(format!("term-{safe}-{millis}.bin"))
}

struct OutputCapture(Option<std::fs::File>);

impl OutputCapture {
    fn new(directory: Option<&Path>, label: &str, millis: u128) -> Self {
        let file = directory.and_then(|directory| create_output_capture(directory, label, millis));
        Self(file)
    }

    fn tee(&mut self, bytes: &[u8]) {
        if let Some(file) = &mut self.0 {
            let _ = file.write_all(bytes);
        }
    }
}

fn create_output_capture(directory: &Path, label: &str, millis: u128) -> Option<std::fs::File> {
    let path = capture_path(directory, label, millis);
    match std::fs::File::create(&path) {
        Ok(file) => Some(file),
        Err(error) => {
            tracing::warn!(
                path = %path.display(),
                %error,
                "MIMUX_TERM_CAPTURE cannot create the capture file"
            );
            None
        }
    }
}

/// Terminal output read by the PTY reader thread. Closing the channel without `Failed` means EOF.
enum PtyOutput {
    Data(TerminalData),
    Resize(TerminalDimensions),
    Failed,
}

/// Forwards PTY output until EOF, a read failure, or the bridge dropping its receiver.
///
/// A full channel blocks this thread, so the PTY stops draining and backpressures the terminal
/// program instead of buffering without limit.
fn read_output(
    mut reader: TerminalReader,
    output_sender: &Sender<PtyOutput>,
    capture: &mut OutputCapture,
    mut quick_reads: Option<QuickReadFeed>,
) {
    let mut buffer = [0u8; limits::READ_BUFFER_BYTES];
    loop {
        let chunk = match reader.read_output(&mut buffer) {
            Ok(TerminalRead::Bytes(0)) => return,
            Ok(TerminalRead::Bytes(count)) => &buffer[..count],
            Ok(TerminalRead::Resize(size)) => {
                if output_sender
                    .blocking_send(PtyOutput::Resize(size))
                    .is_err()
                {
                    return;
                }
                continue;
            }
            Err(error) => {
                tracing::info!(%error, "terminal output ended without EOF");
                let _ = output_sender.blocking_send(PtyOutput::Failed);
                return;
            }
        };
        capture.tee(chunk);
        if let Some(quick_reads) = quick_reads.as_mut() {
            quick_reads.ingest(chunk);
        }
        let Ok(data) = TerminalData::try_new(chunk.to_vec()) else {
            let _ = output_sender.blocking_send(PtyOutput::Failed);
            return;
        };
        if output_sender.blocking_send(PtyOutput::Data(data)).is_err() {
            return;
        }
    }
}

fn spawn_output_reader(
    reader: TerminalReader,
    output_sender: Sender<PtyOutput>,
    capture_label: String,
    quick_reads: Option<QuickReadFeed>,
) -> std::thread::JoinHandle<()> {
    let capture_directory = std::env::var("MIMUX_TERM_CAPTURE").ok().map(PathBuf::from);
    let capture_millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| duration.as_millis());
    std::thread::spawn(move || {
        let mut capture =
            OutputCapture::new(capture_directory.as_deref(), &capture_label, capture_millis);
        read_output(reader, &output_sender, &mut capture, quick_reads);
    })
}

pub(crate) fn server_frame(frame: &TerminalServerFrame) -> bytes::Bytes {
    encode_terminal_server_frame(frame).into()
}

#[derive(Debug)]
enum BridgeStop {
    PeerClosed,
    ProtocolViolation,
    OutputEnded,
    AccessEnded,
    InputClosed,
    ResizeFailed,
    ControlSaturated,
}

async fn shutdown_terminal_and_reader(
    session: Box<dyn TerminalSession>,
    reader_handle: std::thread::JoinHandle<()>,
) {
    let _ = tokio::task::spawn_blocking(move || {
        session.shutdown();
        reader_handle.join()
    })
    .await;
}

/// What the PTY reader thread hands recent-file detection from each output chunk.
struct QuickReadFeed {
    ingestor: TerminalQuickReadIngestor,
    candidates: DetectionCandidates,
}

impl QuickReadFeed {
    fn ingest(&mut self, chunk: &[u8]) {
        self.candidates.enqueue(self.ingestor.ingest(chunk));
    }
}

struct RecentFileDetection {
    worker: DetectionWorker,
    quick_reads: QuickReadFeed,
    updates: TerminalQuickReadUpdates,
}

fn start_recent_file_detection(
    recent_files: RecentFileBridge,
    working_directory: Arc<dyn TerminalWorkingDirectory>,
    stop: &CancellationToken,
) -> RecentFileDetection {
    let (worker, updates) = recent_files.start_worker(working_directory, stop.child_token());
    let quick_reads = QuickReadFeed {
        ingestor: TerminalQuickReadIngestor::new(),
        candidates: worker.candidates.clone(),
    };
    RecentFileDetection {
        worker,
        quick_reads,
        updates,
    }
}

/// What a bridge sends after the stream's handshake.
pub(crate) struct BridgeOutput {
    pub(crate) resize_notifications: bool,
    pub(crate) capture_label: String,
    /// Continues the compression history of the frames the handshake sent.
    pub(crate) encoder: TerminalServerFrameEncoder,
    pub(crate) recent_files: Option<RecentFileBridge>,
    /// The recent files the handshake sent, which later updates describe changes from.
    pub(crate) recent_files_sent: RecentFiles,
    pub(crate) output_cadence: Option<TerminalOutputCadence>,
    /// Records the peer's input as this machine's terminal in use; absent for a session another
    /// host runs.
    pub(crate) terminal_use: Option<crate::sleep_hold::TerminalUse>,
}

#[expect(
    clippy::too_many_lines,
    reason = "the bridge starts its workers, follows its peer, and stops its workers in order"
)]
pub(crate) async fn bridge(
    socket: StreamSocket,
    mut session: Box<dyn TerminalSession>,
    output: BridgeOutput,
    access_cancellation: crate::connections::ConnectionCancellation,
) {
    let BridgeOutput {
        resize_notifications,
        capture_label,
        encoder,
        recent_files,
        mut recent_files_sent,
        output_cadence,
        terminal_use,
    } = output;
    let recent_files = recent_files.map(|recent_files| (recent_files, session.working_directory()));
    let visibility_control = session.visibility_control();
    let mut attached_terminal = session.attached_terminal();
    let Some(io) = session.take_io() else {
        tracing::error!("terminal byte streams were already transferred");
        let _ = tokio::task::spawn_blocking(move || session.shutdown()).await;
        return;
    };
    let (reader, input) = io.into_parts();
    let StreamSocket {
        reader: mut peer,
        writer,
    } = socket;
    let stop = CancellationToken::new();

    let detection = recent_files.map(|(recent_files, working_directory)| {
        start_recent_file_detection(recent_files, working_directory, &stop)
    });
    let (detection_worker, quick_reads, mut recent_file_updates) = match detection {
        Some(RecentFileDetection {
            worker,
            quick_reads,
            updates,
        }) => (Some(worker), Some(quick_reads), Some(updates)),
        None => (None, None, None),
    };

    let (pty_sender, pty_receiver) = tokio::sync::mpsc::channel(limits::OUTPUT_CHANNEL_DEPTH);
    let reader_handle = spawn_output_reader(reader, pty_sender, capture_label.clone(), quick_reads);
    let (visibility, output_gate, visibility_worker) =
        start_visibility_worker(visibility_control, &stop);
    let (shown, show_worker) = start_show_worker(session.companion_control(), &stop);
    let (control_sender, control_receiver) =
        tokio::sync::mpsc::channel(limits::CONTROL_CHANNEL_DEPTH);
    let (input_last_at, output_policy) =
        OutputPolicy::new(output_cadence, output_gate, resize_notifications);
    let mut output = tokio::spawn(forward_output(
        pty_receiver,
        control_receiver,
        writer,
        stop.clone(),
        encoder,
        capture_label,
        output_policy,
    ));

    let reason = loop {
        tokio::select! {
            () = access_cancellation.cancelled() => break BridgeStop::AccessEnded,
            _ = &mut output => break BridgeStop::OutputEnded,
            message = peer.next() => {
                let Some(Ok(encoded)) = message else {
                    break BridgeStop::PeerClosed;
                };
                let frame = decode_terminal_client_frame(encoded);
                let mut peer_state = PeerState {
                    session: session.as_mut(),
                    visibility: &visibility,
                    shown: shown.as_ref(),
                    input: &input,
                    input_last_at: &input_last_at,
                    terminal_use: terminal_use.as_ref(),
                    control: &control_sender,
                    access_cancellation: &access_cancellation,
                };
                if let Some(reason) = peer_state.apply(frame, &mut output).await {
                    break reason;
                }
            }
            Some(attached) = receive_attached_terminal(&mut attached_terminal), if attached_terminal.is_some() => {
                if control_sender.try_send(TerminalServerFrame::Attached(attached)).is_err() {
                    break BridgeStop::ControlSaturated;
                }
            }
            Some(files) = receive_recent_file_update(&mut recent_file_updates), if recent_file_updates.is_some() => {
                let Some(update) = TerminalRecentFilesUpdate::between(&recent_files_sent, &files) else {
                    continue;
                };
                recent_files_sent = files;
                if control_sender.try_send(TerminalServerFrame::RecentFiles(update)).is_err() {
                    break BridgeStop::ControlSaturated;
                }
            }
        }
    };
    tracing::info!(?reason, "terminal bridge stopped");

    stop.cancel();
    let _ = visibility_worker.await;
    let _ = show_worker.await;
    drop(control_sender);
    drop(input);
    // A finished output task has already dropped its writer, and its handle cannot be polled again.
    if !matches!(reason, BridgeStop::OutputEnded)
        && let Ok(Some(mut writer)) = output.await
        && matches!(reason, BridgeStop::ProtocolViolation)
    {
        reset_stream(&mut writer);
    }
    shutdown_terminal_and_reader(session, reader_handle).await;
    finish_detection_worker(detection_worker).await;
}

/// The bridge resources that peer frames act on.
///
/// The session is borrowed mutably because `TerminalSession` is `Send` but not `Sync`.
struct PeerState<'bridge> {
    session: &'bridge mut dyn TerminalSession,
    /// The peer's latest view, which [`apply_visibility`] applies.
    visibility: &'bridge watch::Sender<Option<TerminalView>>,
    /// The terminal the peer last asked to show, which [`apply_shown`] shows; none for
    /// attachments that show no companions.
    shown: Option<&'bridge watch::Sender<Option<AttachedTerminal>>>,
    input: &'bridge TerminalInput,
    /// When the peer last sent input, which the output task's cadence reads.
    input_last_at: &'bridge watch::Sender<Option<tokio::time::Instant>>,
    terminal_use: Option<&'bridge crate::sleep_hold::TerminalUse>,
    control: &'bridge Sender<TerminalServerFrame>,
    access_cancellation: &'bridge crate::connections::ConnectionCancellation,
}

impl PeerState<'_> {
    /// A full input queue stops peer reads, so QUIC flow control reaches the client.
    async fn send_input(
        &mut self,
        input: TerminalInputFrame,
        output: &mut tokio::task::JoinHandle<Option<StreamWriter>>,
    ) -> Option<BridgeStop> {
        tokio::select! {
            sent = self.input.send(input) => sent.is_err().then_some(BridgeStop::InputClosed),
            () = self.access_cancellation.cancelled() => Some(BridgeStop::AccessEnded),
            _ = output => Some(BridgeStop::OutputEnded),
        }
    }

    /// Applies one peer frame and returns why the bridge stops, if it must.
    async fn apply(
        &mut self,
        frame: Result<TerminalClientFrame, DecodeTerminalFrameError>,
        output: &mut tokio::task::JoinHandle<Option<StreamWriter>>,
    ) -> Option<BridgeStop> {
        match frame {
            Ok(TerminalClientFrame::Input(data)) => {
                self.input_last_at
                    .send_replace(Some(tokio::time::Instant::now()));
                if let Some(terminal_use) = self.terminal_use {
                    terminal_use.record_input();
                }
                self.send_input(TerminalInputFrame::Typed(data.into_bytes().into()), output)
                    .await
            }
            Ok(TerminalClientFrame::AutomaticInput(data)) => {
                self.send_input(
                    TerminalInputFrame::Automatic(data.into_bytes().into()),
                    output,
                )
                .await
            }
            Ok(TerminalClientFrame::Resize(dimensions)) => {
                let (cols, rows) = (dimensions.columns(), dimensions.rows());
                let error = self.session.resize(dimensions).err()?;
                tracing::warn!(
                    cols,
                    rows,
                    error = format!("{error:#}"),
                    "terminal resize failed"
                );
                Some(BridgeStop::ResizeFailed)
            }
            Ok(TerminalClientFrame::ResumeProbe(nonce)) => {
                let ack = TerminalServerFrame::ResumeProbeAck(nonce);
                self.control
                    .try_send(ack)
                    .is_err()
                    .then_some(BridgeStop::ControlSaturated)
            }
            Ok(TerminalClientFrame::Visibility(view)) => {
                self.visibility.send_replace(Some(view));
                None
            }
            Ok(TerminalClientFrame::Show(attached)) => {
                if let Some(shown) = self.shown {
                    shown.send_replace(Some(attached));
                } else {
                    tracing::debug!(
                        ?attached,
                        "the attachment shows no companions, so it ignores a show frame"
                    );
                }
                None
            }
            Err(error) => {
                tracing::warn!(%error, "terminal peer protocol error");
                Some(BridgeStop::ProtocolViolation)
            }
        }
    }
}

/// The sender of the peer's view changes, the gate they set on the output, and the worker that
/// applies them.
fn start_visibility_worker(
    control: Arc<dyn TerminalVisibilityControl>,
    stop: &CancellationToken,
) -> (
    watch::Sender<Option<TerminalView>>,
    watch::Receiver<OutputGate>,
    tokio::task::JoinHandle<()>,
) {
    let (visibility, requests) = watch::channel(None);
    let (gate, gate_receiver) = watch::channel(OutputGate::Open);
    let worker = tokio::spawn(apply_visibility(control, requests, gate, stop.clone()));
    (visibility, gate_receiver, worker)
}

/// Applies the peer's latest view to the attachment off the bridge's loop, so a slow control,
/// such as `ssh` to another host, holds back neither input nor output. Changes apply in order,
/// and one that arrives while another applies replaces any not yet applied; a failure leaves the
/// stream open.
///
/// For an attachment that repaints withheld output, the gate drops output from before a withheld
/// view applies, so the attachment's last output before it stops does not reach the peer, and
/// opens before a later view applies, so the repaint does. A withheld view that fails to apply
/// reopens the gate and repaints, since the attachment kept drawing while its output dropped.
async fn apply_visibility(
    control: Arc<dyn TerminalVisibilityControl>,
    mut requested: watch::Receiver<Option<TerminalView>>,
    gate: watch::Sender<OutputGate>,
    stop: CancellationToken,
) {
    let repaints = control.repaints_withheld_output();
    loop {
        tokio::select! {
            () = stop.cancelled() => return,
            changed = requested.changed() => {
                if changed.is_err() {
                    return;
                }
            }
        }
        let Some(view) = *requested.borrow_and_update() else {
            continue;
        };
        let withheld = view == TerminalView::Withheld;
        if repaints {
            gate.send_replace(if withheld {
                OutputGate::Dropping
            } else {
                OutputGate::Open
            });
        }
        let applying = tokio::task::spawn_blocking({
            let control = Arc::clone(&control);
            move || control.set_view(view)
        });
        // A stopping bridge leaves a change already applying to finish within its control's bound.
        let applied = tokio::select! {
            () = stop.cancelled() => return,
            applied = applying => applied,
        };
        let failed = match applied {
            Ok(Ok(())) => false,
            Ok(Err(error)) => {
                tracing::warn!(
                    ?view,
                    error = format!("{error:#}"),
                    "terminal visibility change failed"
                );
                true
            }
            Err(error) => {
                tracing::warn!(%error, "terminal visibility worker failed");
                true
            }
        };
        if failed && withheld && repaints {
            gate.send_replace(OutputGate::Open);
            let control = Arc::clone(&control);
            let repainting = tokio::task::spawn_blocking(move || control.repaint());
            let repainted = tokio::select! {
                () = stop.cancelled() => return,
                repainted = repainting => repainted,
            };
            match repainted {
                Ok(Ok(())) => {}
                Ok(Err(error)) => tracing::warn!(
                    error = format!("{error:#}"),
                    "terminal repaint after a failed withheld view failed"
                ),
                Err(error) => tracing::warn!(%error, "terminal repaint worker failed"),
            }
        }
    }
}

/// The sender of the peer's show requests, none for attachments that show no companions, and the
/// worker that applies them.
fn start_show_worker(
    control: Option<Arc<dyn TerminalCompanionControl>>,
    stop: &CancellationToken,
) -> (
    Option<watch::Sender<Option<AttachedTerminal>>>,
    tokio::task::JoinHandle<()>,
) {
    let Some(control) = control else {
        return (None, tokio::spawn(async {}));
    };
    let (shown, requested) = watch::channel(None);
    let worker = tokio::spawn(apply_shown(control, requested, stop.clone()));
    (Some(shown), worker)
}

/// Shows the terminal the peer last asked for off the bridge's loop, since a flip waits on the
/// multiplexer; a request that arrives while another applies replaces any not yet applied.
async fn apply_shown(
    control: Arc<dyn TerminalCompanionControl>,
    mut requested: watch::Receiver<Option<AttachedTerminal>>,
    stop: CancellationToken,
) {
    loop {
        tokio::select! {
            () = stop.cancelled() => return,
            changed = requested.changed() => {
                if changed.is_err() {
                    return;
                }
            }
        }
        let Some(attached) = *requested.borrow_and_update() else {
            continue;
        };
        let showing = tokio::task::spawn_blocking({
            let control = Arc::clone(&control);
            move || control.show(attached)
        });
        // A stopping bridge leaves a flip already under way to finish, which the attachment's
        // shutdown ends.
        let shown = tokio::select! {
            () = stop.cancelled() => return,
            shown = showing => shown,
        };
        match shown {
            Ok(Ok(())) => {}
            Ok(Err(error)) => tracing::warn!(
                ?attached,
                error = format!("{error:#}"),
                "showing a session's terminal failed"
            ),
            Err(error) => tracing::warn!(%error, "terminal show worker failed"),
        }
    }
}

/// The terminal the attachment shows once it changes; once the attachment stops reporting it,
/// `None`, after which the receiver is gone.
async fn receive_attached_terminal(
    receiver: &mut Option<watch::Receiver<AttachedTerminal>>,
) -> Option<AttachedTerminal> {
    if receiver.as_mut()?.changed().await.is_err() {
        *receiver = None;
    }
    Some(*receiver.as_mut()?.borrow_and_update())
}

/// The next recent files; once detection stops, `None`, after which the receiver is gone.
async fn receive_recent_file_update(
    receiver: &mut Option<TerminalQuickReadUpdates>,
) -> Option<RecentFiles> {
    let files = receiver.as_mut()?.changed().await;
    if files.is_none() {
        *receiver = None;
    }
    files
}

async fn finish_detection_worker(worker: Option<DetectionWorker>) {
    let Some(worker) = worker else {
        return;
    };
    drop(worker.candidates);
    let _ = worker.handle.await;
}

#[cfg(test)]
mod tests {
    use std::{
        io::Read,
        path::Path,
        sync::{Arc, Mutex, PoisonError},
        time::Duration,
    };

    use mimux_application::ports::{TerminalReader, TerminalVisibilityControl};
    use mimux_wire::terminal::TerminalView;
    use tokio::sync::{Notify, watch};
    use tokio_util::sync::CancellationToken;

    use super::{
        OutputCapture, OutputGate, PtyOutput, apply_visibility, capture_path, spawn_output_reader,
    };

    /// An attachment that repaints withheld output but cannot stop its output.
    #[derive(Default)]
    struct UnsuspendableAttachment {
        repaints: Mutex<u32>,
        repainted: Notify,
    }

    impl TerminalVisibilityControl for UnsuspendableAttachment {
        fn set_view(&self, view: TerminalView) -> anyhow::Result<()> {
            anyhow::ensure!(view != TerminalView::Withheld, "suspend-client failed");
            Ok(())
        }

        fn repaints_withheld_output(&self) -> bool {
            true
        }

        fn repaint(&self) -> anyhow::Result<()> {
            *self.repaints.lock().unwrap_or_else(PoisonError::into_inner) += 1;
            self.repainted.notify_one();
            Ok(())
        }
    }

    #[tokio::test]
    async fn a_withheld_view_that_fails_reopens_the_output_and_repaints() {
        let attachment = Arc::new(UnsuspendableAttachment::default());
        let (views, requested) = watch::channel(None);
        let (gate, gates) = watch::channel(OutputGate::Open);
        let stop = CancellationToken::new();
        let worker = tokio::spawn(apply_visibility(
            Arc::clone(&attachment) as Arc<dyn TerminalVisibilityControl>,
            requested,
            gate,
            stop.clone(),
        ));

        views.send_replace(Some(TerminalView::Withheld));
        let repainted =
            tokio::time::timeout(Duration::from_secs(5), attachment.repainted.notified()).await;
        assert!(repainted.is_ok(), "the attachment was never repainted");
        stop.cancel();
        worker.await.unwrap();

        assert_eq!(*gates.borrow(), OutputGate::Open);
        assert_eq!(*attachment.repaints.lock().unwrap(), 1);
    }

    struct EndlessRead;

    struct FailedRead;

    impl Read for FailedRead {
        fn read(&mut self, _buffer: &mut [u8]) -> std::io::Result<usize> {
            Err(std::io::ErrorKind::ConnectionAborted.into())
        }
    }

    impl Read for EndlessRead {
        fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
            buffer.fill(b'x');
            Ok(buffer.len())
        }
    }

    #[test]
    fn output_reader_waits_for_capacity_and_exits_when_the_bridge_stops() {
        let (output_sender, mut output_receiver) = tokio::sync::mpsc::channel(1);

        let handle = spawn_output_reader(
            TerminalReader::Bytes(Box::new(EndlessRead)),
            output_sender,
            "t".to_owned(),
            None,
        );

        assert!(matches!(
            output_receiver.blocking_recv(),
            Some(PtyOutput::Data(_))
        ));
        assert!(matches!(
            output_receiver.blocking_recv(),
            Some(PtyOutput::Data(_))
        ));
        drop(output_receiver);
        handle.join().unwrap();
    }

    #[test]
    fn output_reader_closes_the_channel_on_eof() {
        let (output_sender, mut output_receiver) = tokio::sync::mpsc::channel(4);

        let handle = spawn_output_reader(
            TerminalReader::Bytes(Box::new(std::io::empty())),
            output_sender,
            "t".to_owned(),
            None,
        );
        handle.join().unwrap();

        assert!(output_receiver.blocking_recv().is_none());
    }

    #[test]
    fn output_reader_reports_a_failed_read_before_closing_the_channel() {
        let (output_sender, mut output_receiver) = tokio::sync::mpsc::channel(4);

        let handle = spawn_output_reader(
            TerminalReader::Bytes(Box::new(FailedRead)),
            output_sender,
            "t".to_owned(),
            None,
        );
        handle.join().unwrap();

        assert!(matches!(
            output_receiver.blocking_recv(),
            Some(PtyOutput::Failed)
        ));
        assert!(output_receiver.blocking_recv().is_none());
    }

    #[test]
    fn output_reader_exits_when_peer_channel_closes() {
        let (output_sender, output_receiver) = tokio::sync::mpsc::channel(1);
        drop(output_receiver);

        let handle = spawn_output_reader(
            TerminalReader::Bytes(Box::new(EndlessRead)),
            output_sender,
            "t".to_owned(),
            None,
        );
        handle.join().unwrap();
    }

    #[test]
    fn capture_path_sanitizes_and_names() {
        assert_eq!(
            capture_path(Path::new("/tmp/cap"), "a/b c", 123),
            Path::new("/tmp/cap/term-a_b_c-123.bin")
        );
    }

    #[test]
    fn output_capture_writes_when_enabled() {
        let directory = tempfile::tempdir().unwrap();
        let mut capture = OutputCapture::new(Some(directory.path()), "ssh", 42);
        capture.tee(b"hello ");
        capture.tee(b"world");

        assert_eq!(
            std::fs::read(directory.path().join("term-ssh-42.bin")).unwrap(),
            b"hello world"
        );
    }

    #[test]
    fn output_capture_is_noop_when_disabled() {
        let directory = tempfile::tempdir().unwrap();
        let mut capture = OutputCapture::new(None, "ssh", 42);
        capture.tee(b"x");

        assert!(
            std::fs::read_dir(directory.path())
                .unwrap()
                .next()
                .is_none()
        );
    }
}
