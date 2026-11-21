#![cfg(unix)]
#![allow(clippy::unwrap_used, reason = "unwrap can be used in test setup")]

//! Drives terminal WebTransport behavior through a real server with stubbed external tools.

use std::{
    path::{Path, PathBuf},
    process::Child,
    time::Duration,
};

use bytes::Bytes;
use futures_util::{SinkExt, StreamExt};
use mimux_models::{RecentFiles, SessionName};
use mimux_wire::terminal::{
    TerminalClientFrame, TerminalData, TerminalDimensions, TerminalHello, TerminalReconnectPolicy,
    TerminalServerFrame, TerminalTarget, TerminalVisibility, decode_terminal_server_frame,
    encode_terminal_client_frame, encode_terminal_hello,
};
use support::Channel;

mod catalog;
mod direct_shell;
mod echo_terminal;
pub(crate) mod herdr_core;
mod mux_bridges;
mod output_cadence;
mod panes;
mod paths;
mod quick_read;
mod sessions;
mod stream_protocol;
mod tool_sessions;
mod withheld_output;
use crate::support;

mod common {
    use super::*;

    pub fn spawn_server(port: u16, cwd: &Path, tmux_source: &str) -> Child {
        use std::os::unix::fs::symlink;

        super::support::migrate_data_home(&cwd.join("xdg-data"));
        let executable_dir = cwd.join(format!("mimux-test-bin-{port}"));
        std::fs::create_dir(&executable_dir).unwrap();
        symlink(tmux_source, executable_dir.join("tmux")).unwrap();
        super::support::server_command(cwd, &[&executable_dir])
            .args([
                "--port",
                &port.to_string(),
                "--interface",
                "127.0.0.1",
                "--mux",
                "tmux",
            ])
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap()
    }

    pub fn stub_tmux_empty() -> &'static str {
        "/usr/bin/true"
    }

    /// Reports `itest` as present, then prints attach arguments and runs `cat`.
    /// The marker distinguishes createless named attaches from the picker bridge.
    pub fn stub_tmux_echo_args() -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let script = dir.path().join("tmux");
        std::fs::write(
            &script,
            "#!/bin/sh\ncase \"$*\" in\n  'list-sessions -F #{session_name}:#{session_attached}') printf 'itest:0\\n' ;;\n  'has-session -t =itest') exit 0 ;;\n  '-N -u -T sync set-option -w -t =itest: window-size smallest ; attach-session -t =itest') printf 'TMUX_ARGS:%s\\n' \"$*\"; exec cat ;;\n  *) printf 'unexpected tmux args: %s\\n' \"$*\" >&2; exit 64 ;;\nesac\n",
        ).unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        dir.keep().join("tmux")
    }

    /// Reports `itest` as present, then exits cleanly after emitting one marker.
    pub fn stub_tmux_exits() -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let script = dir.path().join("tmux");
        std::fs::write(
            &script,
            "#!/bin/sh\ncase \"$*\" in\n  'list-sessions -F #{session_name}:#{session_attached}') printf 'itest:0\\n' ;;\n  'has-session -t =itest') exit 0 ;;\n  '-N -u -T sync set-option -w -t =itest: window-size smallest ; attach-session -t =itest') printf 'TMUX_EXITED\\n' ;;\n  *) exit 64 ;;\nesac\n",
        ).unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        dir.keep().join("tmux")
    }

    /// Records every invocation in a marker file before failing.
    pub fn stub_tmux_marks_calls() -> (tempfile::TempDir, PathBuf) {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let marker = dir.path().join("called");
        let script = dir.path().join("tmux");
        std::fs::write(
            &script,
            format!("#!/bin/sh\ntouch '{}'\nexit 1\n", marker.display()),
        )
        .unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        let path = script.clone();
        (dir, path)
    }

    pub fn spawn_server_with_mux(port: u16, cwd: &Path, mux: &str, executable_dir: &Path) -> Child {
        super::support::migrate_data_home(&cwd.join("xdg-data"));
        super::support::server_command(cwd, &[executable_dir])
            .args([
                "--port",
                &port.to_string(),
                "--interface",
                "127.0.0.1",
                "--mux",
                mux,
            ])
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap()
    }

    pub fn spawn_server_from_settings(port: u16, cwd: &Path, executable_dir: &Path) -> Child {
        super::support::migrate_data_home(&cwd.join("xdg-data"));
        super::support::server_command(cwd, &[executable_dir])
            .args(["--port", &port.to_string(), "--interface", "127.0.0.1"])
            .args(super::support::WEBTRANSPORT_PORT_EPHEMERAL_ARGS)
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap()
    }

    pub fn strict_tmux() -> tempfile::TempDir {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().unwrap();
        let script = dir.path().join("tmux");
        std::fs::write(
            &script,
            "#!/bin/sh\ncase \"$*\" in\n  'list-sessions -F #{session_name}:#{session_attached}') printf 'itest:0\\n' ;;\n  'has-session -t =itest') exit 0 ;;\n  'has-session -t =missing') exit 1 ;;\n  '-N -u -T sync set-option -w -t =itest: window-size smallest ; attach-session -t =itest') printf 'TMUX_EXISTING_READY\\n'; exec cat ;;\n  *) printf 'unexpected tmux args: %s\\n' \"$*\" >&2; exit 64 ;;\nesac\n",
        ).unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        dir
    }
}

type TestWebTransport = support::streaming::TerminalClientStream;

fn terminal_dimensions() -> TerminalDimensions {
    TerminalDimensions::try_new(120, 40).unwrap()
}

fn session_name(value: &str) -> SessionName {
    SessionName::try_new(value.to_owned()).unwrap()
}

fn terminal_open_request(target: TerminalTarget) -> mimux_wire::pb::stream_open::Request {
    mimux_wire::pb::stream_open::Request::Terminal(encode_terminal_hello(&TerminalHello {
        held_recent_files: None,
        target,
        dimensions: terminal_dimensions(),
        visibility: TerminalVisibility::Shown,
        output_cadence: None,
    }))
}

async fn open_terminal(port: u16, target: TerminalTarget) -> TestWebTransport {
    TestWebTransport::new(support::open_stream(port, terminal_open_request(target)).await)
}

async fn open_named_terminal(port: u16, name: &str) -> TestWebTransport {
    open_terminal(
        port,
        TerminalTarget::Named(mimux_models::HostSession::local(session_name(name))),
    )
    .await
}

async fn send_client_frame(ws: &mut TestWebTransport, frame: &TerminalClientFrame) {
    ws.send(Bytes::from(encode_terminal_client_frame(frame)))
        .await
        .unwrap();
}

async fn next_server_frame(ws: &mut TestWebTransport) -> TerminalServerFrame {
    let encoded = ws.next().await.unwrap().unwrap();
    decode_terminal_server_frame(encoded).unwrap()
}

async fn next_recent_files(ws: &mut TestWebTransport) -> RecentFiles {
    tokio::time::timeout(Duration::from_secs(3), wait_for_recent_files(ws))
        .await
        .unwrap()
}

async fn wait_for_recent_files(ws: &mut TestWebTransport) -> RecentFiles {
    loop {
        let frame = next_server_frame(ws).await;
        if let TerminalServerFrame::RecentFiles(_) = frame {
            return ws.recent_files().clone();
        }
    }
}

async fn connect_named_terminal(port: u16, name: &str) -> TestWebTransport {
    let mut ws = open_named_terminal(port, name).await;
    let reconnect_policy = if name == mimux_server::ECHO_TERM {
        TerminalReconnectPolicy::Explicit
    } else {
        TerminalReconnectPolicy::Automatic
    };
    let hello = next_server_frame(&mut ws).await;
    assert!(
        matches!(hello, TerminalServerFrame::Hello { reconnect_policy: actual, .. } if actual == reconnect_policy),
        "unexpected terminal hello: {hello:?}"
    );
    ws
}

async fn send_terminal_input(ws: &mut TestWebTransport, bytes: Vec<u8>) {
    let data = TerminalData::try_new(bytes).unwrap();
    send_client_frame(ws, &TerminalClientFrame::Input(data)).await;
}

enum SocketEvent {
    Frame(TerminalServerFrame),
    InvalidFrame(String),
    Closed,
    TimedOut,
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum TimeoutAction {
    Continue,
    Stop,
}

#[must_use]
fn decode_socket_event(encoded: bytes::Bytes) -> SocketEvent {
    match decode_terminal_server_frame(encoded) {
        Ok(frame) => SocketEvent::Frame(frame),
        Err(error) => SocketEvent::InvalidFrame(error.to_string()),
    }
}

async fn next_socket_event<S>(ws: &mut S, wait: Duration) -> SocketEvent
where
    S: futures_util::Stream<Item = Result<Bytes, std::io::Error>> + Unpin,
{
    match tokio::time::timeout(wait, ws.next()).await {
        Ok(Some(Ok(encoded))) => decode_socket_event(encoded),
        Ok(Some(Err(_)) | None) => SocketEvent::Closed,
        Err(_) => SocketEvent::TimedOut,
    }
}

async fn append_next_output<S>(
    ws: &mut S,
    output: &mut Vec<u8>,
    wait: Duration,
    timeout_action: TimeoutAction,
) -> bool
where
    S: futures_util::Stream<Item = Result<Bytes, std::io::Error>> + Unpin,
{
    match next_socket_event(ws, wait).await {
        SocketEvent::Frame(TerminalServerFrame::Output(data)) => {
            output.extend_from_slice(data.as_bytes());
            true
        }
        SocketEvent::Frame(_) | SocketEvent::InvalidFrame(_) => true,
        SocketEvent::Closed => false,
        SocketEvent::TimedOut => timeout_action == TimeoutAction::Continue,
    }
}

async fn collect_terminal_output<S, F>(
    ws: &mut S,
    bound: Duration,
    wait: Duration,
    timeout_action: TimeoutAction,
    complete: F,
) -> Vec<u8>
where
    S: futures_util::Stream<Item = Result<Bytes, std::io::Error>> + Unpin,
    F: Fn(&[u8]) -> bool,
{
    let deadline = tokio::time::Instant::now() + bound;
    let mut output = Vec::new();
    while tokio::time::Instant::now() < deadline
        && !complete(&output)
        && append_next_output(ws, &mut output, wait, timeout_action).await
    {}
    output
}

async fn collect_until_terminal_ready<S>(ws: &mut S, ready: &str) -> Vec<u8>
where
    S: futures_util::Stream<Item = Result<Bytes, std::io::Error>> + Unpin,
{
    collect_terminal_output(
        ws,
        Duration::from_millis(1500),
        Duration::from_millis(300),
        TimeoutAction::Stop,
        |output| {
            let output = String::from_utf8_lossy(output);
            output.contains("hello") && output.contains(ready)
        },
    )
    .await
}
