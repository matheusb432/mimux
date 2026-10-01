//! Long-lived terminal byte and event pumps.

use std::{
    io::{Read, Write as _},
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use futures_util::{SinkExt, StreamExt};
use mimux_application::{
    ports::{TerminalInput, TerminalSession, TerminalWorkingDirectory},
    terminal::quick_read::{TerminalQuickReadIngestor, TerminalQuickReadUpdates},
};
use mimux_infra::pty::{ChildSpec, PtyProcess};
use mimux_models::RecentFiles;
use mimux_wire::terminal::{
    DecodeTerminalFrameError, TerminalClientFrame, TerminalData, TerminalServerFrame,
    decode_terminal_client_frame, encode_terminal_server_frame,
};
use tokio::sync::mpsc::{Receiver, Sender};
use tokio_util::sync::CancellationToken;

use crate::{
    recent_files::{DetectionCandidates, DetectionWorker, RecentFileBridge},
    state::StreamState,
    webtransport::{StreamSocket, StreamWriter, reset_stream},
};

pub(crate) mod limits;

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
    Failed,
}

/// Forwards PTY output until EOF, a read failure, or the bridge dropping its receiver.
///
/// A full channel blocks this thread, so the PTY stops draining and backpressures the terminal
/// program instead of buffering without limit.
fn read_output(
    mut reader: Box<dyn Read + Send>,
    output_sender: &Sender<PtyOutput>,
    capture: &mut OutputCapture,
    mut quick_read_ingestor: Option<TerminalQuickReadIngestor>,
    candidate_sender: Option<&DetectionCandidates>,
) {
    let mut buffer = [0u8; limits::READ_BUFFER_BYTES];
    loop {
        let chunk = match reader.read(&mut buffer) {
            Ok(0) => return,
            Ok(count) => &buffer[..count],
            Err(error) => {
                tracing::info!(%error, "terminal output ended without EOF");
                let _ = output_sender.blocking_send(PtyOutput::Failed);
                return;
            }
        };
        capture.tee(chunk);
        if let (Some(ingestor), Some(candidate_sender)) =
            (quick_read_ingestor.as_mut(), candidate_sender)
        {
            candidate_sender.enqueue(ingestor.ingest(chunk));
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
    reader: Box<dyn Read + Send>,
    output_sender: Sender<PtyOutput>,
    capture_label: String,
    quick_read_ingestor: Option<TerminalQuickReadIngestor>,
    candidate_sender: Option<DetectionCandidates>,
) -> std::thread::JoinHandle<()> {
    let capture_directory = std::env::var("MIMUX_TERM_CAPTURE").ok().map(PathBuf::from);
    let capture_millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| duration.as_millis());
    std::thread::spawn(move || {
        let mut capture =
            OutputCapture::new(capture_directory.as_deref(), &capture_label, capture_millis);
        read_output(
            reader,
            &output_sender,
            &mut capture,
            quick_read_ingestor,
            candidate_sender.as_ref(),
        );
    })
}

pub(crate) fn server_frame(frame: &TerminalServerFrame) -> bytes::Bytes {
    encode_terminal_server_frame(frame).into()
}

/// Writes control frames ahead of PTY output until the PTY ends, the peer stops reading, or the
/// bridge stops.
///
/// Announces `Ended` only at PTY EOF, so a failed read leaves the peer free to reconnect.
/// Returns the writer when the bridge stops first, so teardown decides how the stream ends.
async fn forward_output(
    mut pty_output: Receiver<PtyOutput>,
    mut control: Receiver<TerminalServerFrame>,
    mut writer: StreamWriter,
    stop: CancellationToken,
) -> Option<StreamWriter> {
    loop {
        let frame = tokio::select! {
            biased;
            () = stop.cancelled() => return Some(writer),
            // Wakes teardown even while input backpressure keeps the bridge from reading the peer.
            _ = writer.get_mut().stopped() => return None,
            Some(frame) = control.recv() => frame,
            output = pty_output.recv() => match output {
                Some(PtyOutput::Data(data)) => TerminalServerFrame::Output(data),
                Some(PtyOutput::Failed) => return None,
                None => break,
            },
        };
        tokio::select! {
            () = stop.cancelled() => return Some(writer),
            sent = writer.send(server_frame(&frame)) => {
                if sent.is_err() {
                    return None;
                }
            }
        }
    }
    let _ = tokio::time::timeout(Duration::from_millis(limits::CLOSE_GRACE_MS), async {
        writer
            .send(server_frame(&TerminalServerFrame::Ended))
            .await?;
        writer.close().await
    })
    .await;
    None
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

fn start_recent_file_detection(
    recent_files: Option<RecentFileBridge>,
    working_directory: Option<Arc<dyn TerminalWorkingDirectory>>,
    stop: &CancellationToken,
) -> (
    Option<DetectionWorker>,
    Option<TerminalQuickReadIngestor>,
    Option<DetectionCandidates>,
    Option<TerminalQuickReadUpdates>,
) {
    let ingestor = recent_files
        .as_ref()
        .map(|_| TerminalQuickReadIngestor::new());
    let (worker, updates) = match (recent_files, working_directory) {
        (Some(recent_files), Some(working_directory)) => {
            let (worker, updates) =
                recent_files.start_worker(working_directory, stop.child_token());
            (Some(worker), Some(updates))
        }
        (Some(recent_files), None) => (None, Some(recent_files.updates)),
        (None, _) => (None, None),
    };
    let candidates = worker.as_ref().map(|worker| worker.candidates.clone());
    (worker, ingestor, candidates, updates)
}

pub(crate) async fn bridge(
    socket: StreamSocket,
    mut session: Box<dyn TerminalSession>,
    capture_label: String,
    recent_files: Option<RecentFileBridge>,
    access_cancellation: crate::connections::ConnectionCancellation,
) {
    let working_directory = recent_files.as_ref().map(|_| session.working_directory());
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

    let (detection_worker, quick_read_ingestor, candidate_sender, mut recent_file_updates) =
        start_recent_file_detection(recent_files, working_directory, &stop);

    let (pty_sender, pty_receiver) = tokio::sync::mpsc::channel(limits::OUTPUT_CHANNEL_DEPTH);
    let reader_handle = spawn_output_reader(
        reader,
        pty_sender,
        capture_label,
        quick_read_ingestor,
        candidate_sender,
    );
    let (control_sender, control_receiver) =
        tokio::sync::mpsc::channel(limits::CONTROL_CHANNEL_DEPTH);
    let mut output = tokio::spawn(forward_output(
        pty_receiver,
        control_receiver,
        writer,
        stop.clone(),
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
                    input: &input,
                    control: &control_sender,
                    access_cancellation: &access_cancellation,
                };
                if let Some(reason) = peer_state.apply(frame, &mut output).await {
                    break reason;
                }
            }
            files = receive_recent_file_update(&mut recent_file_updates), if recent_file_updates.is_some() => {
                match files {
                    Some(files) => {
                        let files = TerminalServerFrame::RecentFiles(files);
                        if control_sender.try_send(files).is_err() {
                            break BridgeStop::ControlSaturated;
                        }
                    }
                    None => recent_file_updates = None,
                }
            }
        }
    };
    tracing::info!(?reason, "terminal bridge stopped");

    stop.cancel();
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
    input: &'bridge TerminalInput,
    control: &'bridge Sender<TerminalServerFrame>,
    access_cancellation: &'bridge crate::connections::ConnectionCancellation,
}

impl PeerState<'_> {
    /// Applies one peer frame and returns why the bridge stops, if it must.
    async fn apply(
        &mut self,
        frame: Result<TerminalClientFrame, DecodeTerminalFrameError>,
        output: &mut tokio::task::JoinHandle<Option<StreamWriter>>,
    ) -> Option<BridgeStop> {
        match frame {
            Ok(TerminalClientFrame::Input(data)) => {
                // A full input queue stops peer reads, so QUIC flow control reaches the client.
                tokio::select! {
                    sent = self.input.send(data.into_bytes().to_vec()) => {
                        sent.is_err().then_some(BridgeStop::InputClosed)
                    }
                    () = self.access_cancellation.cancelled() => Some(BridgeStop::AccessEnded),
                    _ = output => Some(BridgeStop::OutputEnded),
                }
            }
            Ok(TerminalClientFrame::Resize(dimensions)) => {
                let (cols, rows) = (dimensions.columns(), dimensions.rows());
                let error = self.session.resize(cols, rows).err()?;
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
            Err(error) => {
                tracing::warn!(%error, "terminal peer protocol error");
                Some(BridgeStop::ProtocolViolation)
            }
        }
    }
}

async fn receive_recent_file_update(
    receiver: &mut Option<TerminalQuickReadUpdates>,
) -> Option<RecentFiles> {
    receiver.as_mut()?.changed().await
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
    use std::{io::Read, path::Path};

    use super::{OutputCapture, PtyOutput, capture_path, spawn_output_reader};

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
            Box::new(EndlessRead),
            output_sender,
            "t".to_owned(),
            None,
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
            Box::new(std::io::empty()),
            output_sender,
            "t".to_owned(),
            None,
            None,
        );
        handle.join().unwrap();

        assert!(output_receiver.blocking_recv().is_none());
    }

    #[test]
    fn output_reader_reports_a_failed_read_before_closing_the_channel() {
        let (output_sender, mut output_receiver) = tokio::sync::mpsc::channel(4);

        let handle = spawn_output_reader(
            Box::new(FailedRead),
            output_sender,
            "t".to_owned(),
            None,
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
            Box::new(EndlessRead),
            output_sender,
            "t".to_owned(),
            None,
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
