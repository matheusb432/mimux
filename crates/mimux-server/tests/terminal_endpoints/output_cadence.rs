//! Holds a spinner's idle redraws to the cadence a terminal hello asks for, while echo goes out at
//! once.
#![allow(clippy::panic, reason = "unexpected frames fail the test")]

use std::{path::PathBuf, time::Duration};

use mimux_models::HostSession;
use mimux_wire::terminal::{
    TerminalHello, TerminalOutputCadence, TerminalServerFrame, TerminalTarget, TerminalVisibility,
    encode_terminal_hello,
};
use tokio::time::Instant;

use super::{
    SocketEvent, TestWebTransport, common, next_server_frame, next_socket_event,
    send_terminal_input, session_name, support, terminal_dimensions,
};

/// Reports `itest` as present and attaches it to a spinner redrawing every 50 ms, whose terminal
/// echoes input.
fn stub_tmux_spinner() -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let script = dir.path().join("tmux");
    std::fs::write(
        &script,
        "#!/bin/sh\ncase \"$*\" in\n  'list-sessions -F #{session_name}:#{session_attached}') printf 'itest:0\\n' ;;\n  'has-session -t =itest') exit 0 ;;\n  '-N -u -T sync set-option -w -t =itest: window-size smallest ; attach-session -t =itest') exec sh -c 'while :; do printf \"\\r-\"; sleep 0.05; printf \"\\r|\"; sleep 0.05; done' ;;\n  *) exit 64 ;;\nesac\n",
    )
    .unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    dir.keep().join("tmux")
}

fn cadence(interval_ms: u32) -> TerminalOutputCadence {
    TerminalOutputCadence::try_from_interval_ms(interval_ms).unwrap()
}

async fn open_spinner(
    port: u16,
    output_cadence: Option<TerminalOutputCadence>,
) -> TestWebTransport {
    let request =
        mimux_wire::pb::stream_open::Request::Terminal(encode_terminal_hello(&TerminalHello {
            phone: false,
            resize_notifications: false,
            held_recent_files: None,
            target: TerminalTarget::Named(HostSession::local(session_name("itest"))),
            dimensions: terminal_dimensions(),
            visibility: TerminalVisibility::Shown,
            output_cadence,
        }));
    let mut ws = TestWebTransport::new(support::open_stream(port, request).await);
    let hello = next_server_frame(&mut ws).await;
    assert!(
        matches!(hello, TerminalServerFrame::Hello { .. }),
        "unexpected terminal hello: {hello:?}"
    );
    ws
}

#[derive(Debug, Default)]
struct OutputCount {
    frames: u32,
    bytes: usize,
}

/// Counts the output frames that arrive within `window`.
async fn count_output(ws: &mut TestWebTransport, window: Duration) -> OutputCount {
    let deadline = Instant::now() + window;
    let mut count = OutputCount::default();
    while let Some(wait) = deadline.checked_duration_since(Instant::now()) {
        match next_socket_event(ws, wait).await {
            SocketEvent::Frame(TerminalServerFrame::Output(data)) => {
                count.frames += 1;
                count.bytes += data.len();
            }
            SocketEvent::Frame(_) => {}
            SocketEvent::InvalidFrame(error) => panic!("invalid frame: {error}"),
            SocketEvent::Closed => panic!("the spinner's stream closed"),
            SocketEvent::TimedOut => break,
        }
    }
    count
}

/// Waits for the next output frame and returns how long it took.
async fn next_output_after(ws: &mut TestWebTransport, start: Instant) -> (Vec<u8>, Duration) {
    loop {
        match next_socket_event(ws, Duration::from_secs(3)).await {
            SocketEvent::Frame(TerminalServerFrame::Output(data)) => {
                return (data.as_bytes().to_vec(), start.elapsed());
            }
            SocketEvent::Frame(_) => {}
            SocketEvent::InvalidFrame(error) => panic!("invalid frame: {error}"),
            SocketEvent::Closed | SocketEvent::TimedOut => panic!("no output arrived"),
        }
    }
}

#[tokio::test]
async fn spinner_redraws_follow_the_requested_cadence() {
    let stub = stub_tmux_spinner();
    let cwd = tempfile::tempdir().unwrap();
    let server = support::spawn_on_free_port(|port| {
        common::spawn_server(port, cwd.path(), stub.to_str().unwrap())
    });
    let window = Duration::from_secs(2);
    let mut immediate = open_spinner(server.port(), None).await;
    let mut paced = open_spinner(server.port(), Some(cadence(250))).await;

    let (immediate, paced) = tokio::join!(
        count_output(&mut immediate, window),
        count_output(&mut paced, window)
    );

    assert!(
        immediate.frames >= 20,
        "without a cadence every redraw goes out: {immediate:?}"
    );
    assert!(
        paced.frames <= 10,
        "a 250 ms cadence allows about 8 frames in 2 s: {paced:?}"
    );
}

#[tokio::test]
async fn echo_goes_out_without_waiting_for_the_cadence() {
    let stub = stub_tmux_spinner();
    let cwd = tempfile::tempdir().unwrap();
    let server = support::spawn_on_free_port(|port| {
        common::spawn_server(port, cwd.path(), stub.to_str().unwrap())
    });
    let mut ws = open_spinner(
        server.port(),
        Some(cadence(TerminalOutputCadence::INTERVAL_MS_MAX)),
    )
    .await;
    next_output_after(&mut ws, Instant::now()).await;
    let (_, first_hold) = next_output_after(&mut ws, Instant::now()).await;

    let typed = Instant::now();
    send_terminal_input(&mut ws, b"Z".to_vec()).await;
    let (echo, echo_wait) = next_output_after(&mut ws, typed).await;

    assert!(
        first_hold >= Duration::from_millis(500),
        "idle redraws wait for the cadence, but one came after {first_hold:?}"
    );
    assert!(echo.contains(&b'Z'), "expected the echo, got {echo:?}");
    assert!(
        echo_wait < Duration::from_millis(500),
        "the echo waited {echo_wait:?}"
    );
}
