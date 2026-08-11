//! Long-lived terminal byte and event pumps.

use std::{
    io::{Read, Write as _},
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use axum::extract::ws::{Message, WebSocket};
use futures_util::{SinkExt, StreamExt, stream::SplitSink};
use mimux_application::ports::TerminalSession;
use mimux_infra::pty::{ChildSpec, PtyProcess};
use mimux_wire::terminal::{
    TerminalClientMessage, TerminalServerMessage, encode_terminal_server_message,
};
use tokio::sync::mpsc::{Receiver, Sender, error::TrySendError};

use self::{
    cancellation::BridgeCancellation,
    core::{BridgeCore, BridgeInput, BridgeOutput, BridgeStopReason, PeerFrame},
};
use crate::state::StreamState;

pub(crate) mod cancellation;
pub(crate) mod core;
pub(crate) mod cwd;
pub(crate) mod limits;

#[cfg(feature = "benchmark-support")]
pub mod benchmark_support {
    pub use super::core::{BridgeCore, BridgeInput, BridgeOutput, BridgeStopReason, PeerFrame};
}

pub const ECHO_TERM: &str = "__mimux_echo__";

pub(crate) const PICK_CAPTURE_LABEL: &str = "pick";
const ECHO_CAPTURE_LABEL: &str = "echo";

pub(crate) fn validate_cwd(raw: &str) -> Option<PathBuf> {
    if raw.is_empty() {
        return None;
    }
    let path = PathBuf::from(raw);
    path.is_dir().then_some(path)
}

pub(crate) async fn echo_attach(mut socket: WebSocket, state: &StreamState) {
    let mode = match encode_terminal_server_message(&TerminalServerMessage::Mode { attach: false })
    {
        Ok(mode) => mode,
        Err(error) => {
            eprintln!("mimux-server: failed to encode terminal mode: {error}");
            let _ = socket.send(Message::Close(None)).await;
            return;
        }
    };
    let spec = ChildSpec {
        program: "cat".to_owned(),
        args: Vec::new(),
    };
    let session = match PtyProcess::spawn_raw(&spec, &state.cwd) {
        Ok(session) => session,
        Err(error) => {
            let rejection = TerminalServerMessage::Rejected {
                reason: format!("terminal open failed: {error}"),
            };
            if let Ok(frame) = encode_terminal_server_message(&rejection) {
                let _ = socket.send(Message::text(frame)).await;
            }
            let _ = socket.send(Message::Close(None)).await;
            return;
        }
    };
    let _ = socket.send(Message::text(mode)).await;
    bridge(
        socket,
        Box::new(session),
        ECHO_CAPTURE_LABEL.to_owned(),
        cwd::CwdTracking::Disabled,
    )
    .await;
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
    output_sender: Sender<Vec<u8>>,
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
                    match output_sender.try_send(buffer[..count].to_vec()) {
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

fn poll_cwd(
    session: &mut dyn TerminalSession,
    home: Option<&Path>,
    cwd_previous: &mut Option<PathBuf>,
    output_sender: &Sender<Message>,
    cancellation: &BridgeCancellation,
) {
    if let Some(pid) = session.child_pid()
        && let Some(directory) = cwd::read_child_cwd(pid)
        && cwd::should_emit_cwd(cwd_previous.as_deref(), &directory)
    {
        let label = cwd::TabLabel::for_cwd(&directory, home);
        let frame = match cwd::cwd_frame(&label) {
            Ok(frame) => frame,
            Err(error) => {
                eprintln!("mimux-server: failed to encode terminal cwd: {error}");
                cancellation.cancel();
                return;
            }
        };
        let _ = output_sender.try_send(Message::text(frame));
        *cwd_previous = Some(directory);
    }
}

fn peer_frame<E>(message: Result<Message, E>) -> Option<PeerFrame> {
    match message {
        Ok(Message::Binary(data)) => Some(PeerFrame::Input(data.to_vec())),
        Ok(Message::Text(text)) => match serde_json::from_str::<TerminalClientMessage>(&text) {
            Ok(TerminalClientMessage::Resize { cols, rows }) if cols > 0 && rows > 0 => {
                Some(PeerFrame::Resize { cols, rows })
            }
            Ok(TerminalClientMessage::HeartbeatAck) => Some(PeerFrame::HeartbeatAck),
            _ => None,
        },
        Ok(Message::Ping(_) | Message::Pong(_)) => None,
        Ok(Message::Close(_)) | Err(_) => Some(PeerFrame::Closed),
    }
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
) -> DriveOutcome {
    loop {
        match core.poll_output() {
            BridgeOutput::Timeout(deadline) => return DriveOutcome::WaitUntil(deadline),
            BridgeOutput::ToPeerBinary(bytes) => {
                if forward_send(output_sender, cancellation, Message::binary(bytes)) {
                    return DriveOutcome::Aborted;
                }
            }
            BridgeOutput::ToPeerControl(message) => {
                let frame = match encode_terminal_server_message(&message) {
                    Ok(frame) => Message::text(frame),
                    Err(error) => {
                        eprintln!("mimux-server: failed to encode terminal control: {error}");
                        cancellation.cancel();
                        return DriveOutcome::Aborted;
                    }
                };
                if forward_send(output_sender, cancellation, frame) {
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
                () = token.cancelled() => break,
                message = output_receiver.recv() => {
                    let Some(message) = message else { break };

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
    mut session: Box<dyn TerminalSession>,
    capture_label: String,
    tracking: cwd::CwdTracking,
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
        tokio::sync::mpsc::channel::<Vec<u8>>(limits::OUTPUT_CHANNEL_DEPTH);
    let reader_handle =
        spawn_output_reader(reader, pty_sender, cancellation.clone(), capture_label);

    let (output_sender, output_receiver) =
        tokio::sync::mpsc::channel::<Message>(limits::OUTPUT_CHANNEL_DEPTH);
    let forward_handle = spawn_forward(output_receiver, socket_sender, cancellation.clone());

    let cwd_home = std::env::var_os("HOME").map(PathBuf::from);
    let mut cwd_previous = None;
    let mut cwd_poll = tokio::time::interval(Duration::from_millis(limits::CWD_POLL_MS));
    cwd_poll.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);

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
            _ = cwd_poll.tick(), if tracking == cwd::CwdTracking::Enabled => {
                poll_cwd(
                    session.as_mut(),
                    cwd_home.as_deref(),
                    &mut cwd_previous,
                    &output_sender,
                    &cancellation,
                );
            }
            () = tokio::time::sleep_until(wake) => {
                core.handle_input(BridgeInput::Timeout(now_ms()));
            }
            message = socket_receiver.next() => {
                match message {
                    Some(message) => {
                        if let Some(frame) = peer_frame(message) {
                            core.handle_input(BridgeInput::FromPeer(now_ms(), frame));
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

    if stop_reason != Some(BridgeStopReason::PtyReaderExited) {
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
    if stop_reason == Some(BridgeStopReason::PtyReaderExited) {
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
        let (output_sender, mut output_receiver) = tokio::sync::mpsc::channel::<Vec<u8>>(1);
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
        let (output_sender, mut output_receiver) = tokio::sync::mpsc::channel::<Vec<u8>>(4);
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
        let (output_sender, output_receiver) = tokio::sync::mpsc::channel::<Vec<u8>>(1);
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

    #[test]
    fn validate_cwd_accepts_existing_directory() {
        let directory = std::env::temp_dir();
        assert_eq!(
            super::validate_cwd(&directory.to_string_lossy()),
            Some(directory)
        );
        assert_eq!(super::validate_cwd("/no/such/dir/xyz"), None);
        assert_eq!(super::validate_cwd(""), None);
    }
}
