//! Bridges named tmux sessions over terminal streams, including exits, rejections, and
//! inspection failures.

use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use mimux_wire::terminal::{TerminalReconnectPolicy, TerminalRejection, TerminalServerFrame};

use super::{
    SocketEvent, TERMINAL_OUTPUT_WAIT_MAX, TestWebTransport, collect_terminal_output,
    collect_until_output_contains, common, connect_named_terminal, next_server_frame,
    next_socket_event, open_named_terminal, send_terminal_input, session_name, support,
};

/// The createless attach the stub tmux echoes for the named live session `itest`.
const ATTACH_ARGUMENTS: &str =
    "-N -u -T sync set-option -w -t =itest: window-size smallest ; attach-session -t =itest";

#[derive(Default)]
struct TerminalExitObservation {
    ended: bool,
    closed: bool,
}

async fn record_next_exit(
    ws: &mut TestWebTransport,
    observation: &mut TerminalExitObservation,
    wait: Duration,
) -> bool {
    match next_socket_event(ws, wait).await {
        SocketEvent::Frame(TerminalServerFrame::Ended) => {
            observation.ended = true;
            true
        }
        SocketEvent::Closed => {
            observation.closed = true;
            false
        }
        SocketEvent::Frame(_) | SocketEvent::InvalidFrame(_) => true,
        SocketEvent::TimedOut => false,
    }
}

async fn observe_terminal_exit(ws: &mut TestWebTransport) -> TerminalExitObservation {
    let deadline = tokio::time::Instant::now() + TERMINAL_OUTPUT_WAIT_MAX;
    let mut observation = TerminalExitObservation::default();
    while record_next_exit(
        ws,
        &mut observation,
        deadline.saturating_duration_since(tokio::time::Instant::now()),
    )
    .await
    {}
    observation
}

#[tokio::test]
async fn tmux_named_session_bridges_the_real_server_boundary() {
    let mux = common::strict_tmux();
    let cwd = tempfile::tempdir().unwrap();
    let server = support::spawn_on_free_port(|port| {
        common::spawn_server_with_mux(port, cwd.path(), "tmux", mux.path())
    });

    let mut ws = open_named_terminal(server.port(), "itest").await;
    assert_eq!(
        next_server_frame(&mut ws).await,
        TerminalServerFrame::Hello {
            reconnect_policy: TerminalReconnectPolicy::Automatic,
            stream_state: mimux_wire::terminal::TerminalStreamState::Fresh,
            multiplexer: Some(mimux_models::TerminalMultiplexer::Tmux),
        }
    );

    send_terminal_input(&mut ws, b"hello\n".to_vec()).await;
    let output = collect_until_output_contains(&mut ws, &["hello", "TMUX_EXISTING_READY"]).await;

    assert!(
        String::from_utf8_lossy(&output).contains("hello"),
        "expected tmux PTY byte round trip, got: {output:?}"
    );
    assert!(
        String::from_utf8_lossy(&output).contains("TMUX_EXISTING_READY"),
        "expected the strict tmux attach branch, got: {output:?}"
    );
}

#[tokio::test]
async fn clean_terminal_exit_is_announced_before_socket_close() {
    let stub = common::stub_tmux_exits();
    let cwd = tempfile::tempdir().unwrap();
    let server = support::spawn_on_free_port(|port| {
        common::spawn_server(port, cwd.path(), stub.to_str().unwrap())
    });

    let mut ws = connect_named_terminal(server.port(), "itest").await;

    let observation = observe_terminal_exit(&mut ws).await;

    assert!(observation.ended, "clean terminal exit was not announced");
    assert!(
        observation.closed,
        "socket did not close after terminal exit"
    );
}

#[tokio::test]
async fn term_attach_bridges_bytes_through_stub_tmux() {
    let stub = common::stub_tmux_echo_args();
    let tmp = tempfile::tempdir().unwrap();
    let server = support::spawn_on_free_port(|port| {
        common::spawn_server(port, tmp.path(), stub.to_str().unwrap())
    });

    let mut ws = connect_named_terminal(server.port(), "itest").await;

    // Newline flushes `cat`; PTY echo can duplicate the token.
    send_terminal_input(&mut ws, b"hello\n".to_vec()).await;

    let collected = collect_terminal_output(&mut ws, TERMINAL_OUTPUT_WAIT_MAX, |output| {
        let output = String::from_utf8_lossy(output);
        output.contains(ATTACH_ARGUMENTS) && output.contains("hello")
    })
    .await;

    let output = String::from_utf8_lossy(&collected);

    // A named live session must use a non-starting attach command instead of the picker bridge's
    // attach-or-create command.
    assert!(
        output.contains(ATTACH_ARGUMENTS) && !output.contains("new-session -A -s itest"),
        "expected createless tmux args marker in output (proves resolved session_name attach), got: {output:?}"
    );
    assert!(
        output.contains("hello"),
        "expected 'hello' echo in PTY bridge output, got: {output:?}"
    );

    let _ = ws.close().await;
}

#[tokio::test]
async fn missing_tmux_session_is_rejected_without_opening_a_terminal() {
    let mux = common::strict_tmux();
    let tmp = tempfile::tempdir().unwrap();
    let server = support::spawn_on_free_port(|port| {
        common::spawn_server_with_mux(port, tmp.path(), "tmux", mux.path())
    });

    let mut ws = open_named_terminal(server.port(), "missing").await;

    assert_eq!(
        next_server_frame(&mut ws).await,
        TerminalServerFrame::Rejected {
            error: TerminalRejection::SessionNotFound {
                session_name: session_name("missing"),
            },
        }
    );
    assert!(ws.next().await.is_none());
}

#[tokio::test]
async fn unexpected_tmux_inspection_failure_is_operational_error() {
    let mux = common::strict_tmux();
    let tmp = tempfile::tempdir().unwrap();
    let server = support::spawn_on_free_port(|port| {
        common::spawn_server_with_mux(port, tmp.path(), "tmux", mux.path())
    });

    let mut ws = open_named_terminal(server.port(), "unexpected").await;

    assert_eq!(
        next_server_frame(&mut ws).await,
        TerminalServerFrame::Rejected {
            error: TerminalRejection::SessionInspectionFailed,
        }
    );
}
