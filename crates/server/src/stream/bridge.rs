//! The PTY↔WebSocket driver: a dumb executor over `transport::server::BridgeCore`.
//! It decodes inbound WS frames into `PeerFrame`s, pumps PTY bytes, feeds an
//! injected millisecond clock, and executes the effects the core emits. All
//! liveness/heartbeat/backpressure policy lives in the core, not here.
//!
//! Wire protocol (we own both ends):
//!   client -> server : Binary = raw keystroke bytes; Text = JSON `wire::ClientMsg`
//!   server -> client : Binary = raw pty output bytes; Text = `TermServerMsg` control

use std::{
    io::{Read, Write as _},
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use application::ports::ShellSession;
use axum::extract::ws::{Message, WebSocket};
use futures_util::{SinkExt, StreamExt, stream::SplitSink};
use tokio::sync::mpsc::{Receiver, Sender, error::TrySendError};
use transport::{
    limits,
    protocol::encode_term_server,
    server::{BridgeCore, BridgeInput, BridgeOutput, PeerFrame},
};
use wire::ClientMsg;

use super::cancellation::BridgeCancellation;
use crate::stream::cwd::{self, CwdTracking};

/// While the peer send path is degraded we pump no new PTY output, so nothing
/// wakes the loop to notice recovery until the next heartbeat/liveness deadline
/// (up to 20s away). Poll the send-path depth on this short cadence instead.
const DEGRADED_POLL: Duration = Duration::from_millis(5);

/// `<dir>/term-<sanitized label>-<millis>.bin`. Non `[A-Za-z0-9_-]` → `_`.
pub(crate) fn capture_path(dir: &Path, label: &str, millis: u128) -> PathBuf {
    let safe: String = label
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    dir.join(format!("term-{safe}-{millis}.bin"))
}

/// Optional raw server→client recorder. Active only when `SAPP_TERM_CAPTURE`
/// named a writable directory; a debug aid that never breaks the bridge.
pub(crate) struct OutputCapture(Option<std::fs::File>);

impl OutputCapture {
    pub(crate) fn new(dir: Option<&Path>, label: &str, millis: u128) -> Self {
        let file = dir.and_then(|d| {
            let path = capture_path(d, label, millis);
            match std::fs::File::create(&path) {
                Ok(f) => Some(f),
                Err(e) => {
                    eprintln!(
                        "sapp-serve: SAPP_TERM_CAPTURE: cannot create {}: {e}",
                        path.display()
                    );
                    None
                }
            }
        });
        Self(file)
    }

    pub(crate) fn tee(&mut self, bytes: &[u8]) {
        if let Some(f) = &mut self.0 {
            let _ = f.write_all(bytes);
        }
    }
}

/// Blocking PTY→channel pump. Runs on its own OS thread since the reader is a
/// blocking `Read`; feeds `out_tx` with `try_send` so a saturated (backpressured)
/// peer cancels the bridge instead of stalling this thread forever. The reason
/// for that stop now lives in the core, so a full channel just trips the shared
/// cancellation token.
fn spawn_output_reader(
    reader: Box<dyn Read + Send>,
    out_tx: Sender<Vec<u8>>,
    shutdown: BridgeCancellation,
    capture_label: String,
) -> std::thread::JoinHandle<()> {
    let capture_dir = std::env::var("SAPP_TERM_CAPTURE").ok().map(PathBuf::from);
    let capture_millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis());
    std::thread::spawn(move || {
        let mut reader = reader;
        let mut cap = OutputCapture::new(capture_dir.as_deref(), &capture_label, capture_millis);
        let mut buf = [0u8; limits::READ_BUFFER_BYTES];
        loop {
            match reader.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    cap.tee(&buf[..n]);
                    match out_tx.try_send(buf[..n].to_vec()) {
                        Ok(()) => {}
                        Err(TrySendError::Full(_)) => {
                            shutdown.cancel();
                            break;
                        }
                        Err(TrySendError::Closed(_)) => break,
                    }
                }
            }
        }
    })
}

/// Push a `cwd` label frame when the shell's active directory changed since
/// `last_cwd`. Best-effort (`try_send`): a full channel means the peer isn't
/// draining, and a stale label isn't worth cancelling the bridge over. Bypasses
/// the core — cwd tracking is a driver-side convenience, not bridge protocol.
fn poll_cwd(
    session: &mut dyn ShellSession,
    home: Option<&Path>,
    last_cwd: &mut Option<PathBuf>,
    out_tx: &Sender<Message>,
) {
    if let Some(pid) = session.child_pid()
        && let Some(dir) = cwd::read_child_cwd(pid)
        && cwd::should_emit_cwd(last_cwd.as_deref(), &dir)
    {
        let label = cwd::TabLabel::for_cwd(&dir, home);
        let _ = out_tx.try_send(Message::text(cwd::cwd_frame(&label)));
        *last_cwd = Some(dir);
    }
}

/// Decode one inbound WS message into a `PeerFrame`, or `None` for frames that
/// carry no bridge meaning. Browser Pongs and unrecognized text are `None` so
/// they do NOT refresh liveness — the app-level heartbeat is the sole mechanism.
fn peer_frame<E>(msg: Result<Message, E>) -> Option<PeerFrame> {
    match msg {
        Ok(Message::Binary(data)) => Some(PeerFrame::Input(data.to_vec())),
        Ok(Message::Text(text)) => match serde_json::from_str::<ClientMsg>(&text) {
            Ok(ClientMsg::Resize { cols, rows }) if cols > 0 && rows > 0 => {
                Some(PeerFrame::Resize { cols, rows })
            }
            Ok(ClientMsg::HeartbeatAck) => Some(PeerFrame::HeartbeatAck),
            Ok(ClientMsg::Resume { after }) => Some(PeerFrame::Resume { after }),
            _ => None,
        },
        Ok(Message::Ping(_) | Message::Pong(_)) => None,
        Ok(Message::Close(_)) | Err(_) => Some(PeerFrame::Closed),
    }
}

/// Push `msg` toward the peer via the forward task. Returns `true` when the send
/// path is gone (channel full = peer not draining, or closed = forward exited)
/// and the driver must break to teardown.
fn forward_send(out_tx: &Sender<Message>, shutdown: &BridgeCancellation, msg: Message) -> bool {
    match out_tx.try_send(msg) {
        Ok(()) => false,
        Err(TrySendError::Full(_)) => {
            shutdown.cancel();
            true
        }
        Err(TrySendError::Closed(_)) => true,
    }
}

/// Drain and execute every effect the core has queued. Returns `Some(deadline)`
/// to keep driving, or `None` when the core stopped or the send path vanished
/// (the driver must then break to teardown).
fn drive_outputs(
    core: &mut BridgeCore,
    out_tx: &Sender<Message>,
    shutdown: &BridgeCancellation,
    session: &mut dyn ShellSession,
) -> Option<u64> {
    loop {
        match core.poll_output() {
            BridgeOutput::Timeout(deadline) => return Some(deadline),
            BridgeOutput::ToPeerBinary(bytes) => {
                if forward_send(out_tx, shutdown, Message::binary(bytes)) {
                    return None;
                }
            }
            BridgeOutput::ToPeerControl(msg) => {
                let frame = Message::text(encode_term_server(&msg));
                if forward_send(out_tx, shutdown, frame) {
                    return None;
                }
            }
            BridgeOutput::ToPty(bytes) => {
                if session.input().send(bytes).is_err() {
                    shutdown.cancel();
                    return None;
                }
            }
            BridgeOutput::Resize { cols, rows } => session.resize(cols, rows),
            BridgeOutput::Stop(reason) => {
                // Close the observability gap: the reason was previously discarded.
                eprintln!("sapp-serve: bridge stopped: {reason:?}");
                return None;
            }
        }
    }
}

/// The socket write side, isolated on its own task so a stuck peer can never
/// block the driver loop (and thus can never stall liveness/heartbeat). It
/// pumps `out_rx` to the socket, cancels the bridge on a write failure, and
/// always sends a bounded-grace Close on the way out.
fn spawn_forward(
    mut out_rx: Receiver<Message>,
    mut ws_tx: SplitSink<WebSocket, Message>,
    shutdown: BridgeCancellation,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let token = shutdown.child_token();
        loop {
            tokio::select! {
                () = token.cancelled() => break,
                maybe_msg = out_rx.recv() => {
                    // None == the driver dropped its sender in teardown.
                    let Some(msg) = maybe_msg else { break };

                    tokio::select! {
                        () = token.cancelled() => break,
                        result = ws_tx.send(msg) => {
                            if result.is_err() {
                                shutdown.cancel();
                                break;
                            }
                        }
                    }
                }
            }
        }
        let _ = tokio::time::timeout(
            Duration::from_millis(limits::CLOSE_GRACE_MS),
            ws_tx.send(Message::Close(None)),
        )
        .await;
    })
}

pub(crate) async fn bridge(
    socket: WebSocket,
    mut session: Box<dyn ShellSession>,
    capture_label: String,
    tracking: CwdTracking,
) {
    // Monotonic clock base; the core is fed `Millis` deltas off this.
    let clock_base = tokio::time::Instant::now();
    let now_ms = move || u64::try_from(clock_base.elapsed().as_millis()).unwrap_or(u64::MAX);

    let reader = session.take_reader().expect("reader taken once, on spawn");
    let (ws_tx, mut ws_rx) = socket.split();
    let shutdown = BridgeCancellation::new();

    // PTY reader thread -> driver loop. Bounded: a paused loop backs the reader
    // up, and a fully saturated channel cancels rather than buffering forever.
    let (pty_tx, mut pty_rx) = tokio::sync::mpsc::channel::<Vec<u8>>(limits::OUTPUT_CHANNEL_DEPTH);
    let read_handle = spawn_output_reader(reader, pty_tx, shutdown.clone(), capture_label);

    // Driver loop -> forward task -> ws. Bounded; its queue depth is the
    // backpressure signal the core degrades/recovers on.
    let (out_tx, out_rx) = tokio::sync::mpsc::channel::<Message>(limits::OUTPUT_CHANNEL_DEPTH);
    let forward = spawn_forward(out_rx, ws_tx, shutdown.clone());

    // Active-directory tracking (plain shells only). The first tick fires
    // immediately, seeding the initial label; afterwards we only push on change.
    let cwd_home = std::env::var_os("HOME").map(PathBuf::from);
    let mut last_cwd: Option<PathBuf> = None;
    let mut cwd_poll = tokio::time::interval(Duration::from_millis(limits::CWD_POLL_MS));
    cwd_poll.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);

    let mut core = BridgeCore::new(0);

    'drive: loop {
        // Report the send-path depth so the core can enter/leave the degraded
        // (coalescing) state, then execute every effect it has queued.
        let depth = out_tx.max_capacity() - out_tx.capacity();
        core.handle_input(BridgeInput::OutputDepth(now_ms(), depth));

        let Some(deadline) = drive_outputs(&mut core, &out_tx, &shutdown, session.as_mut()) else {
            break 'drive;
        };

        // Wake at the core's deadline; while degraded, poll sooner so recovery
        // below the low-water mark is noticed promptly.
        let wake = {
            let deadline_at = clock_base + Duration::from_millis(deadline);
            if core.is_degraded() {
                deadline_at.min(tokio::time::Instant::now() + DEGRADED_POLL)
            } else {
                deadline_at
            }
        };

        tokio::select! {
            () = shutdown.cancelled() => break,
            _ = cwd_poll.tick(), if tracking == CwdTracking::Enabled => {
                poll_cwd(session.as_mut(), cwd_home.as_deref(), &mut last_cwd, &out_tx);
            }
            () = tokio::time::sleep_until(wake) => {
                core.handle_input(BridgeInput::Timeout(now_ms()));
            }
            maybe_msg = ws_rx.next() => {
                match maybe_msg {
                    Some(msg) => {
                        if let Some(frame) = peer_frame(msg) {
                            core.handle_input(BridgeInput::FromPeer(now_ms(), frame));
                        }
                    }
                    // Stream end == the peer vanished.
                    None => core.handle_input(BridgeInput::FromPeer(now_ms(), PeerFrame::Closed)),
                }
            }
            // While degraded we stop draining PTY output (coalesce) and let the
            // send path recover; the depth report above still runs each pass.
            maybe_bytes = pty_rx.recv(), if !core.is_degraded() => {
                match maybe_bytes {
                    Some(bytes) => core.handle_input(BridgeInput::FromPty(now_ms(), bytes)),
                    None => core.handle_input(BridgeInput::PtyEof(now_ms())),
                }
            }
        }
    }

    // Signal every task/thread that the bridge is done so a forward task blocked
    // on a stuck socket write unblocks via its cancelled() arm rather than
    // pinning teardown.
    shutdown.cancel();

    // Teardown runs in one direction: the PTY child/input writer and blocking
    // reader first, then our own send half, then the async forwarder. shutdown()
    // blocks (SIGTERM, 2s grace poll, SIGKILL, reap) and the reader join waits
    // on PTY EOF, so both run on one spawn_blocking closure — in order, since
    // the child's death is what EOFs the reader — instead of pinning this
    // runtime worker for the grace period. Dropping `out_tx` (the sole sender)
    // then closes the forward channel, so the forward task sees `None`, sends
    // its Close frame, and exits.
    let _ = tokio::task::spawn_blocking(move || {
        session.shutdown();
        read_handle.join()
    })
    .await;
    drop(out_tx);
    let _ = forward.await;
}

#[cfg(test)]
mod tests {
    use std::{io::Read, path::Path};

    use super::{BridgeCancellation, OutputCapture, capture_path, spawn_output_reader};

    /// A PTY stand-in that always has more output ready.
    struct EndlessRead;
    impl Read for EndlessRead {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            buf.fill(b'x');
            Ok(buf.len())
        }
    }

    #[test]
    fn output_reader_pushes_and_cancels_on_backpressure() {
        // Keep the receiver alive but never drain: the second send sees Full.
        let (out_tx, mut out_rx) = tokio::sync::mpsc::channel::<Vec<u8>>(1);
        let shutdown = BridgeCancellation::new();

        let handle =
            spawn_output_reader(Box::new(EndlessRead), out_tx, shutdown.clone(), "t".into());
        handle.join().unwrap();

        // The first read reaches the peer channel; the saturated second trips
        // the shared cancellation token (the reason now lives in the core).
        assert!(out_rx.try_recv().is_ok());
        assert!(shutdown.child_token().is_cancelled());
    }

    #[test]
    fn output_reader_exits_on_eof_without_cancelling() {
        let (out_tx, mut out_rx) = tokio::sync::mpsc::channel::<Vec<u8>>(4);
        let shutdown = BridgeCancellation::new();

        let handle = spawn_output_reader(
            Box::new(std::io::empty()),
            out_tx,
            shutdown.clone(),
            "t".into(),
        );
        handle.join().unwrap();

        // EOF is ordinary teardown: the reader exits, drops its sender (the
        // channel disconnects), and cancels nothing.
        assert!(!shutdown.child_token().is_cancelled());
        assert!(matches!(
            out_rx.try_recv(),
            Err(tokio::sync::mpsc::error::TryRecvError::Disconnected)
        ));
    }

    #[test]
    fn output_reader_exits_when_peer_channel_closes() {
        let (out_tx, out_rx) = tokio::sync::mpsc::channel::<Vec<u8>>(1);
        drop(out_rx);
        let shutdown = BridgeCancellation::new();

        let handle =
            spawn_output_reader(Box::new(EndlessRead), out_tx, shutdown.clone(), "t".into());
        handle.join().unwrap();

        // Closed is ordinary teardown; the reader must not invent a cancel.
        assert!(!shutdown.child_token().is_cancelled());
    }

    #[test]
    fn capture_path_sanitizes_and_names() {
        let p = capture_path(Path::new("/tmp/cap"), "a/b c", 123);
        assert_eq!(p, Path::new("/tmp/cap/term-a_b_c-123.bin"));
    }

    #[test]
    fn output_capture_writes_when_enabled() {
        let tmp = tempfile::tempdir().unwrap();
        let mut cap = OutputCapture::new(Some(tmp.path()), "ssh", 42);
        cap.tee(b"hello ");
        cap.tee(b"world");
        let got = std::fs::read(tmp.path().join("term-ssh-42.bin")).unwrap();
        assert_eq!(got, b"hello world");
    }

    #[test]
    fn output_capture_is_noop_when_disabled() {
        let tmp = tempfile::tempdir().unwrap();
        let mut cap = OutputCapture::new(None, "ssh", 42);
        cap.tee(b"x");
        assert!(std::fs::read_dir(tmp.path()).unwrap().next().is_none());
    }
}
