//! Long-lived terminal byte and event pumps.

use std::{
    io::{Read, Write as _},
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use axum::extract::ws::{CloseFrame, Message, WebSocket};
use futures_util::{SinkExt, StreamExt, stream::SplitSink};
use mimux_application::ports::TerminalSession;
use mimux_infra::pty::{ChildSpec, PtyProcess};
use mimux_wire::terminal::{
    DecodeTerminalFrameError, TerminalClientFrame, TerminalData, TerminalServerFrame,
    decode_terminal_client_frame, encode_terminal_server_frame,
};
use thiserror::Error;
use tokio::sync::mpsc::{Receiver, Sender, error::TrySendError};

use self::{
    cancellation::BridgeCancellation,
    core::{BridgeCore, BridgeInput, BridgeOutput, BridgeStopReason, PeerFrame},
};
use crate::state::StreamState;

pub(crate) mod cancellation;
pub(crate) mod core;
pub(crate) mod limits;

#[cfg(feature = "benchmark-support")]
pub mod benchmark_support;

pub const ECHO_TERM: &str = "__mimux_echo__";

pub(crate) const PICK_CAPTURE_LABEL: &str = "pick";

pub(crate) fn open_echo_session(state: &StreamState) -> anyhow::Result<Box<dyn TerminalSession>> {
    let spec = ChildSpec {
        program: "cat".to_owned(),
        args: Vec::new(),
    };
    PtyProcess::spawn_raw(&spec, &state.cwd)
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
        let file = directory.and_then(|directory| {
            let path = capture_path(directory, label, millis);
            match std::fs::File::create(&path) {
                Ok(file) => Some(file),
                Err(error) => {
                    eprintln!(
                        "mimux-server: MIMUX_TERM_CAPTURE: cannot create {}: {error}",
                        path.display()
                    );
                    None
                }
            }
        });
        Self(file)
    }

    fn tee(&mut self, bytes: &[u8]) {
        if let Some(file) = &mut self.0 {
            let _ = file.write_all(bytes);
        }
    }
}

fn spawn_output_reader(
    reader: Box<dyn Read + Send>,
    output_sender: Sender<TerminalData>,
    cancellation: BridgeCancellation,
    capture_label: String,
) -> std::thread::JoinHandle<()> {
    let capture_directory = std::env::var("MIMUX_TERM_CAPTURE").ok().map(PathBuf::from);
    let capture_millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| duration.as_millis());
    std::thread::spawn(move || {
        let mut reader = reader;
        let mut capture =
            OutputCapture::new(capture_directory.as_deref(), &capture_label, capture_millis);
        let mut buffer = [0u8; limits::READ_BUFFER_BYTES];
        loop {
            match reader.read(&mut buffer) {
                Ok(0) | Err(_) => break,
                Ok(count) => {
                    capture.tee(&buffer[..count]);
                    let Ok(data) = TerminalData::try_new(buffer[..count].to_vec()) else {
                        cancellation.cancel();
                        break;
                    };
                    match output_sender.try_send(data) {
                        Ok(()) => {}
                        Err(TrySendError::Full(_)) => {
                            cancellation.cancel();
                            break;
                        }
                        Err(TrySendError::Closed(_)) => break,
                    }
                }
            }
        }
    })
}

#[derive(Debug, Error)]
enum PeerFrameError {
    #[error("terminal WebSocket requires binary application frames")]
    TextFrame,
    #[error("terminal hello is only valid as the opening frame")]
    UnexpectedHello,
    #[error(transparent)]
    Decode(#[from] DecodeTerminalFrameError),
    #[cfg(feature = "benchmark-support")]
    #[error("raw terminal control frame is invalid")]
    InvalidRawControl(#[from] serde_json::Error),
}

#[derive(Clone, Copy)]
enum WireProtocol {
    Protobuf,
    #[cfg(feature = "benchmark-support")]
    RawBaseline,
}

#[cfg(feature = "benchmark-support")]
#[derive(serde::Deserialize)]
#[serde(tag = "type")]
enum RawClientControl {
    Resize { cols: u16, rows: u16 },
    HeartbeatAck,
}

fn protobuf_peer_frame(data: bytes::Bytes) -> Result<PeerFrame, PeerFrameError> {
    match decode_terminal_client_frame(data)? {
        TerminalClientFrame::Hello { .. } => Err(PeerFrameError::UnexpectedHello),
        TerminalClientFrame::Input(data) => Ok(PeerFrame::Input(data.into_bytes().to_vec())),
        TerminalClientFrame::Resize(dimensions) => Ok(PeerFrame::Resize {
            cols: dimensions.columns(),
            rows: dimensions.rows(),
        }),
        TerminalClientFrame::HeartbeatAck => Ok(PeerFrame::HeartbeatAck),
    }
}

fn peer_frame<E>(
    message: Result<Message, E>,
    protocol: WireProtocol,
) -> Result<Option<PeerFrame>, PeerFrameError> {
    match message {
        Ok(Message::Binary(data)) => match protocol {
            WireProtocol::Protobuf => protobuf_peer_frame(data).map(Some),
            #[cfg(feature = "benchmark-support")]
            WireProtocol::RawBaseline => Ok(Some(PeerFrame::Input(data.to_vec()))),
        },
        Ok(Message::Text(text)) => match protocol {
            WireProtocol::Protobuf => {
                drop(text);
                Err(PeerFrameError::TextFrame)
            }
            #[cfg(feature = "benchmark-support")]
            WireProtocol::RawBaseline => {
                let control = serde_json::from_str::<RawClientControl>(&text)?;
                Ok(Some(match control {
                    RawClientControl::Resize { cols, rows } => PeerFrame::Resize { cols, rows },
                    RawClientControl::HeartbeatAck => PeerFrame::HeartbeatAck,
                }))
            }
        },
        Ok(Message::Ping(_) | Message::Pong(_)) => Ok(None),
        Ok(Message::Close(_)) | Err(_) => Ok(Some(PeerFrame::Closed)),
    }
}

fn peer_message(frame: TerminalServerFrame, protocol: WireProtocol) -> Message {
    match protocol {
        WireProtocol::Protobuf => Message::binary(encode_terminal_server_frame(&frame)),
        #[cfg(feature = "benchmark-support")]
        WireProtocol::RawBaseline => match frame {
            TerminalServerFrame::Output(data) => Message::Binary(data.into_bytes()),
            TerminalServerFrame::Heartbeat => Message::text(r#"{"type":"Heartbeat"}"#),
            TerminalServerFrame::Ended => Message::text(r#"{"type":"Ended"}"#),
            TerminalServerFrame::Hello => Message::text(r#"{"type":"Hello"}"#),
            TerminalServerFrame::Rejected { .. } => Message::text(r#"{"type":"Rejected"}"#),
        },
    }
}

pub(crate) fn protocol_close_message(reason: &'static str) -> Message {
    Message::Close(Some(CloseFrame {
        code: 1002,
        reason: reason.into(),
    }))
}

fn forward_send(
    output_sender: &Sender<Message>,
    cancellation: &BridgeCancellation,
    message: Message,
) -> bool {
    match output_sender.try_send(message) {
        Ok(()) => false,
        Err(TrySendError::Full(_)) => {
            cancellation.cancel();
            true
        }
        Err(TrySendError::Closed(_)) => true,
    }
}

enum DriveOutcome {
    WaitUntil(u64),
    Stop(BridgeStopReason),
    Aborted,
}

fn drive_outputs(
    core: &mut BridgeCore,
    output_sender: &Sender<Message>,
    cancellation: &BridgeCancellation,
    session: &mut dyn TerminalSession,
    input: &std::sync::mpsc::Sender<Vec<u8>>,
    protocol: WireProtocol,
) -> DriveOutcome {
    loop {
        match core.poll_output() {
            BridgeOutput::Timeout(deadline) => return DriveOutcome::WaitUntil(deadline),
            BridgeOutput::ToPeer(frame) => {
                if forward_send(output_sender, cancellation, peer_message(frame, protocol)) {
                    return DriveOutcome::Aborted;
                }
            }
            BridgeOutput::CloseProtocol => {
                if forward_send(
                    output_sender,
                    cancellation,
                    protocol_close_message("terminal protocol violation"),
                ) {
                    return DriveOutcome::Aborted;
                }
            }
            BridgeOutput::ToPty(bytes) => {
                if input.send(bytes).is_err() {
                    cancellation.cancel();
                    return DriveOutcome::Aborted;
                }
            }
            BridgeOutput::Resize { cols, rows } => session.resize(cols, rows),
            BridgeOutput::Stop(reason) => {
                eprintln!("mimux-server: bridge stopped: {reason:?}");
                return DriveOutcome::Stop(reason);
            }
        }
    }
}

fn spawn_forward(
    mut output_receiver: Receiver<Message>,
    mut socket_sender: SplitSink<WebSocket, Message>,
    cancellation: BridgeCancellation,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let token = cancellation.child_token();
        loop {
            tokio::select! {
                biased;
                message = output_receiver.recv() => {
                    let Some(message) = message else { break };

                    if matches!(message, Message::Close(_)) {
                        let _ = tokio::time::timeout(
                            Duration::from_millis(limits::CLOSE_GRACE_MS),
                            socket_sender.send(message),
                        )
                        .await;
                        return;
                    }

                    tokio::select! {
                        () = token.cancelled() => break,
                        result = socket_sender.send(message) => {
                            if result.is_err() {
                                cancellation.cancel();
                                break;
                            }
                        }
                    }
                }
                () = token.cancelled() => break,
            }
        }
        let _ = tokio::time::timeout(
            Duration::from_millis(limits::CLOSE_GRACE_MS),
            socket_sender.send(Message::Close(None)),
        )
        .await;
    })
}

pub(crate) async fn bridge(
    socket: WebSocket,
    session: Box<dyn TerminalSession>,
    capture_label: String,
) {
    bridge_with_protocol(socket, session, capture_label, WireProtocol::Protobuf).await;
}

fn drains_queued_close(stop_reason: Option<BridgeStopReason>) -> bool {
    matches!(
        stop_reason,
        Some(BridgeStopReason::PtyReaderExited | BridgeStopReason::ProtocolViolation)
    )
}

async fn bridge_with_protocol(
    socket: WebSocket,
    mut session: Box<dyn TerminalSession>,
    capture_label: String,
    protocol: WireProtocol,
) {
    let clock_base = tokio::time::Instant::now();
    let close_grace = Duration::from_millis(limits::CLOSE_GRACE_MS);
    let now_ms = move || u64::try_from(clock_base.elapsed().as_millis()).unwrap_or(u64::MAX);

    let Some(io) = session.take_io() else {
        eprintln!("mimux-server: terminal byte streams were already transferred");
        let _ = tokio::task::spawn_blocking(move || session.shutdown()).await;
        return;
    };
    let (reader, input) = io.into_parts();
    let (socket_sender, mut socket_receiver) = socket.split();
    let cancellation = BridgeCancellation::new();

    let (pty_sender, mut pty_receiver) =
        tokio::sync::mpsc::channel::<TerminalData>(limits::OUTPUT_CHANNEL_DEPTH);
    let reader_handle =
        spawn_output_reader(reader, pty_sender, cancellation.clone(), capture_label);

    let (output_sender, output_receiver) =
        tokio::sync::mpsc::channel::<Message>(limits::OUTPUT_CHANNEL_DEPTH);
    let forward_handle = spawn_forward(output_receiver, socket_sender, cancellation.clone());

    let mut core = BridgeCore::new(0);

    let stop_reason = 'drive: loop {
        let depth = output_sender.max_capacity() - output_sender.capacity();
        core.handle_input(BridgeInput::OutputDepth(now_ms(), depth));

        let deadline = match drive_outputs(
            &mut core,
            &output_sender,
            &cancellation,
            session.as_mut(),
            &input,
            protocol,
        ) {
            DriveOutcome::WaitUntil(deadline) => deadline,
            DriveOutcome::Stop(reason) => break 'drive Some(reason),
            DriveOutcome::Aborted => break 'drive None,
        };

        let wake = {
            let deadline_at = clock_base + Duration::from_millis(deadline);
            if core.is_degraded() {
                deadline_at.min(
                    tokio::time::Instant::now() + Duration::from_millis(limits::DEGRADED_POLL_MS),
                )
            } else {
                deadline_at
            }
        };

        tokio::select! {
            () = cancellation.cancelled() => break 'drive None,
            () = tokio::time::sleep_until(wake) => {
                core.handle_input(BridgeInput::Timeout(now_ms()));
            }
            message = socket_receiver.next() => {
                match message {
                    Some(message) => {
                        match peer_frame(message, protocol) {
                            Ok(Some(frame)) => {
                                core.handle_input(BridgeInput::FromPeer(now_ms(), frame));
                            }
                            Ok(None) => {}
                            Err(error) => {
                                eprintln!("mimux-server: terminal peer protocol error: {error}");
                                core.handle_input(BridgeInput::FromPeer(
                                    now_ms(),
                                    PeerFrame::ProtocolViolation,
                                ));
                            }
                        }
                    }
                    None => {
                        core.handle_input(BridgeInput::FromPeer(now_ms(), PeerFrame::Closed));
                    }
                }
            }
            bytes = pty_receiver.recv(), if !core.is_degraded() => {
                match bytes {
                    Some(bytes) => core.handle_input(BridgeInput::FromPty(now_ms(), bytes)),
                    None => core.handle_input(BridgeInput::PtyEof(now_ms())),
                }
            }
        }
    };

    let drain_queued_close = drains_queued_close(stop_reason);
    if !drain_queued_close {
        cancellation.cancel();
    }
    drop(output_sender);
    drop(input);
    let _ = tokio::task::spawn_blocking(move || {
        session.shutdown();
        reader_handle.join()
    })
    .await;
    let _ = forward_handle.await;
    if drain_queued_close {
        let _ = tokio::time::timeout(close_grace, socket_receiver.next()).await;
    }
    cancellation.cancel();
}

#[cfg(test)]
mod tests {
    use std::{io::Read, path::Path};

    use super::{BridgeCancellation, OutputCapture, capture_path, spawn_output_reader};

    struct EndlessRead;

    impl Read for EndlessRead {
        fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
            buffer.fill(b'x');
            Ok(buffer.len())
        }
    }

    #[test]
    fn output_reader_pushes_and_cancels_on_backpressure() {
        let (output_sender, mut output_receiver) = tokio::sync::mpsc::channel(1);
        let cancellation = BridgeCancellation::new();

        let handle = spawn_output_reader(
            Box::new(EndlessRead),
            output_sender,
            cancellation.clone(),
            "t".to_owned(),
        );
        handle.join().expect("reader thread joins");

        assert!(output_receiver.try_recv().is_ok());
        assert!(cancellation.child_token().is_cancelled());
    }

    #[test]
    fn output_reader_exits_on_eof_without_cancelling() {
        let (output_sender, mut output_receiver) = tokio::sync::mpsc::channel(4);
        let cancellation = BridgeCancellation::new();

        let handle = spawn_output_reader(
            Box::new(std::io::empty()),
            output_sender,
            cancellation.clone(),
            "t".to_owned(),
        );
        handle.join().expect("reader thread joins");

        assert!(!cancellation.child_token().is_cancelled());
        assert!(matches!(
            output_receiver.try_recv(),
            Err(tokio::sync::mpsc::error::TryRecvError::Disconnected)
        ));
    }

    #[test]
    fn output_reader_exits_when_peer_channel_closes() {
        let (output_sender, output_receiver) = tokio::sync::mpsc::channel(1);
        drop(output_receiver);
        let cancellation = BridgeCancellation::new();

        let handle = spawn_output_reader(
            Box::new(EndlessRead),
            output_sender,
            cancellation.clone(),
            "t".to_owned(),
        );
        handle.join().expect("reader thread joins");

        assert!(!cancellation.child_token().is_cancelled());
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
        let directory = tempfile::tempdir().expect("temporary directory");
        let mut capture = OutputCapture::new(Some(directory.path()), "ssh", 42);
        capture.tee(b"hello ");
        capture.tee(b"world");

        assert_eq!(
            std::fs::read(directory.path().join("term-ssh-42.bin")).expect("capture is readable"),
            b"hello world"
        );
    }

    #[test]
    fn output_capture_is_noop_when_disabled() {
        let directory = tempfile::tempdir().expect("temporary directory");
        let mut capture = OutputCapture::new(None, "ssh", 42);
        capture.tee(b"x");

        assert!(
            std::fs::read_dir(directory.path())
                .expect("temporary directory is readable")
                .next()
                .is_none()
        );
    }
}
