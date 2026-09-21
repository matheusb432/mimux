#![cfg(unix)]
#![allow(clippy::unwrap_used, reason = "unwrap can be used in test setup")]

//! Drives terminal WebTransport behavior through a real server with stubbed external tools.

use std::{
    path::{Path, PathBuf},
    process::{Child, Command},
    time::Duration,
};

use futures_util::{SinkExt, StreamExt};
use mimux_models::{RecentFilePath, RecentFiles, SessionName};
use mimux_wire::{
    pb::{
        CheckTerminalSessionRequest, CreateProjectRequest, CreateProjectTerminalSessionsRequest,
        DeleteTerminalSessionRequest, ErrorDetail, ErrorReason, GetSystemSettingsRequest,
        GetUploadFileConstraintsRequest, ListTerminalSessionsRequest,
        SetTerminalShellLifecycleRequest, TerminalShellLifecycle,
        file_service_client::FileServiceClient, project_service_client::ProjectServiceClient,
        system_settings_service_client::SystemSettingsServiceClient,
        terminal_session_service_client::TerminalSessionServiceClient,
    },
    streaming::StreamMessage,
    terminal::{
        TerminalClientFrame, TerminalData, TerminalDimensions, TerminalReconnectPolicy,
        TerminalRejection, TerminalServerFrame, TerminalTarget, decode_terminal_server_frame,
        encode_terminal_client_frame,
    },
};
use prost::Message as _;
use support::Channel;

mod support;

mod common {
    use super::*;

    pub fn spawn_server(port: u16, cwd: &Path, tmux_source: &str) -> Child {
        use std::os::unix::fs::symlink;

        super::support::migrate_data_home(&cwd.join("xdg-data"));
        let executable_dir = cwd.join(format!("mimux-test-bin-{port}"));
        std::fs::create_dir(&executable_dir).unwrap();
        symlink(tmux_source, executable_dir.join("tmux")).unwrap();
        let path = std::iter::once(executable_dir)
            .chain(std::env::split_paths(
                &std::env::var_os("PATH").unwrap_or_default(),
            ))
            .collect::<Vec<_>>();

        Command::new(env!("CARGO_BIN_EXE_mimux-server"))
            .args([
                "--port",
                &port.to_string(),
                "--interface",
                "127.0.0.1",
                "--mux",
                "tmux",
            ])
            .env("LOOM_DATA_DIR", cwd.join("loom-data"))
            .env("PATH", std::env::join_paths(path).unwrap())
            .env("XDG_DATA_HOME", cwd.join("xdg-data"))
            .env("XDG_STATE_HOME", cwd.join("xdg-state"))
            .env_remove("MIMUX_LOG")
            .current_dir(cwd)
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap()
    }

    pub fn stub_tmux_empty() -> &'static str {
        "/bin/true"
    }

    /// Reports `itest` as present, then prints attach arguments and runs `cat`.
    /// The marker distinguishes createless named attaches from the picker bridge.
    pub fn stub_tmux_echo_args() -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let script = dir.path().join("tmux");
        std::fs::write(
            &script,
            "#!/bin/sh\ncase \"$*\" in\n  'list-sessions -F #{session_name}:#{session_attached}') printf 'itest:0\\n' ;;\n  'has-session -t =itest') exit 0 ;;\n  '-N attach-session -t =itest') printf 'TMUX_ARGS:%s\\n' \"$*\"; exec cat ;;\n  *) printf 'unexpected tmux args: %s\\n' \"$*\" >&2; exit 64 ;;\nesac\n",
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
            "#!/bin/sh\ncase \"$*\" in\n  'list-sessions -F #{session_name}:#{session_attached}') printf 'itest:0\\n' ;;\n  'has-session -t =itest') exit 0 ;;\n  '-N attach-session -t =itest') printf 'TMUX_EXITED\\n' ;;\n  *) exit 64 ;;\nesac\n",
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
        let path = std::iter::once(executable_dir.to_path_buf())
            .chain(std::env::split_paths(
                &std::env::var_os("PATH").unwrap_or_default(),
            ))
            .collect::<Vec<_>>();
        let mut command = Command::new(env!("CARGO_BIN_EXE_mimux-server"));
        command.args([
            "--port",
            &port.to_string(),
            "--interface",
            "127.0.0.1",
            "--mux",
            mux,
        ]);
        command
            .env("PATH", std::env::join_paths(path).unwrap())
            .env("LOOM_DATA_DIR", cwd.join("loom-data"))
            .env("XDG_DATA_HOME", cwd.join("xdg-data"))
            .env("XDG_STATE_HOME", cwd.join("xdg-state"))
            .current_dir(cwd)
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap()
    }

    pub fn spawn_server_from_settings(port: u16, cwd: &Path, executable_dir: &Path) -> Child {
        super::support::migrate_data_home(&cwd.join("xdg-data"));
        let path = std::iter::once(executable_dir.to_path_buf())
            .chain(std::env::split_paths(
                &std::env::var_os("PATH").unwrap_or_default(),
            ))
            .collect::<Vec<_>>();
        Command::new(env!("CARGO_BIN_EXE_mimux-server"))
            .args(["--port", &port.to_string(), "--interface", "127.0.0.1"])
            .env("PATH", std::env::join_paths(path).unwrap())
            .env("SHELL", "/bin/sh")
            .env("LOOM_DATA_DIR", cwd.join("loom-data"))
            .env("XDG_DATA_HOME", cwd.join("xdg-data"))
            .env("XDG_STATE_HOME", cwd.join("xdg-state"))
            .current_dir(cwd)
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
            "#!/bin/sh\ncase \"$*\" in\n  'list-sessions -F #{session_name}:#{session_attached}') printf 'itest:0\\n' ;;\n  'has-session -t =itest') exit 0 ;;\n  'has-session -t =missing') exit 1 ;;\n  '-N attach-session -t =itest') printf 'TMUX_EXISTING_READY\\n'; exec cat ;;\n  *) printf 'unexpected tmux args: %s\\n' \"$*\" >&2; exit 64 ;;\nesac\n",
        ).unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        dir
    }
}

type TestWebTransport = support::streaming::ClientStream;

fn terminal_dimensions() -> TerminalDimensions {
    TerminalDimensions::try_new(120, 40).unwrap()
}

fn session_name(value: &str) -> SessionName {
    SessionName::try_new(value).unwrap()
}

async fn connect_terminal(port: u16) -> TestWebTransport {
    support::open_stream(port, mimux_wire::pb::stream_open::Request::Terminal(true)).await
}

async fn send_client_frame(ws: &mut TestWebTransport, frame: &TerminalClientFrame) {
    ws.send(StreamMessage::binary(encode_terminal_client_frame(frame)))
        .await
        .unwrap();
}

async fn send_named_hello(ws: &mut TestWebTransport, name: &str) {
    send_client_frame(
        ws,
        &TerminalClientFrame::Hello {
            target: TerminalTarget::Named(session_name(name)),
            dimensions: terminal_dimensions(),
        },
    )
    .await;
}

async fn next_server_frame(ws: &mut TestWebTransport) -> TerminalServerFrame {
    let message = ws.next().await.unwrap().unwrap();
    let encoded = match message {
        StreamMessage::Binary(encoded) => Some(encoded),
        _ => None,
    }
    .unwrap();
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
        if let TerminalServerFrame::RecentFiles(files) = frame {
            return files;
        }
    }
}

async fn next_close_code(ws: &mut TestWebTransport) -> u32 {
    let message = ws.next().await.unwrap().unwrap();
    let close = match message {
        StreamMessage::Close(Some(close)) => Some(close),
        _ => None,
    }
    .unwrap();
    close.code
}

async fn connect_named_terminal(port: u16, name: &str) -> TestWebTransport {
    let mut ws = connect_terminal(port).await;
    send_named_hello(&mut ws, name).await;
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

#[tokio::test]
async fn picker_target_completes_the_in_band_handshake() {
    let tmp = tempfile::tempdir().unwrap();
    let server = support::spawn_on_free_port(|port| {
        common::spawn_server(port, tmp.path(), common::stub_tmux_empty())
    });
    let mut ws = connect_terminal(server.port()).await;

    send_client_frame(
        &mut ws,
        &TerminalClientFrame::Hello {
            target: TerminalTarget::Picker,
            dimensions: terminal_dimensions(),
        },
    )
    .await;

    assert_eq!(
        next_server_frame(&mut ws).await,
        TerminalServerFrame::Hello {
            reconnect_policy: TerminalReconnectPolicy::Explicit,
            stream_state: mimux_wire::terminal::TerminalStreamState::Fresh,
            resume_probe_supported: true,
        }
    );
    let _ = ws.close().await;
}

#[tokio::test]
async fn one_listener_serves_terminal_websocket_and_native_grpc() {
    let tmp = tempfile::tempdir().unwrap();
    let server = support::spawn_on_free_port(|port| {
        common::spawn_server(port, tmp.path(), common::stub_tmux_empty())
    });

    let channel = support::connect(server.port()).await;
    let response = FileServiceClient::new(channel)
        .get_upload_file_constraints(GetUploadFileConstraintsRequest {})
        .await
        .unwrap()
        .into_inner();
    assert!(response.size_bytes_max > 0);

    let mut ws = connect_named_terminal(server.port(), mimux_server::ECHO_TERM).await;
    send_terminal_input(&mut ws, b"hello ws still upgrades\n".to_vec()).await;
    let output = collect_until_terminal_ready(&mut ws, "ws still upgrades").await;
    assert!(String::from_utf8_lossy(&output).contains("ws still upgrades"));
}

async fn send_terminal_input(ws: &mut TestWebTransport, bytes: Vec<u8>) {
    let data = TerminalData::try_new(bytes).unwrap();
    send_client_frame(ws, &TerminalClientFrame::Input(data)).await;
}

#[tokio::test]
async fn foreground_probe_preserves_the_open_terminal_and_echoes_the_nonce() {
    let tmp = tempfile::tempdir().unwrap();
    let server = support::spawn_on_free_port(|port| {
        common::spawn_server(port, tmp.path(), common::stub_tmux_empty())
    });
    let mut ws = connect_named_terminal(server.port(), mimux_server::ECHO_TERM).await;
    for nonce in [1, u64::MAX] {
        send_client_frame(&mut ws, &TerminalClientFrame::ResumeProbe(nonce)).await;
        assert_eq!(
            next_server_frame(&mut ws).await,
            TerminalServerFrame::ResumeProbeAck(nonce)
        );
    }
    send_terminal_input(&mut ws, b"same terminal after probe\n".to_vec()).await;
    let output = collect_until_terminal_ready(&mut ws, "same terminal after probe").await;
    assert!(String::from_utf8_lossy(&output).contains("same terminal after probe"));
}

enum SocketEvent {
    Frame(TerminalServerFrame),
    InvalidFrame(String),
    Control,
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
    S: futures_util::Stream<Item = Result<StreamMessage, std::io::Error>> + Unpin,
{
    match tokio::time::timeout(wait, ws.next()).await {
        Ok(Some(Ok(StreamMessage::Binary(encoded)))) => decode_socket_event(encoded),
        Ok(Some(Ok(StreamMessage::Close(_)) | Err(_)) | None) => SocketEvent::Closed,
        Ok(Some(Ok(_))) => SocketEvent::Control,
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
    S: futures_util::Stream<Item = Result<StreamMessage, std::io::Error>> + Unpin,
{
    match next_socket_event(ws, wait).await {
        SocketEvent::Frame(TerminalServerFrame::Output(data)) => {
            output.extend_from_slice(data.as_bytes());
            true
        }
        SocketEvent::Frame(_) | SocketEvent::InvalidFrame(_) | SocketEvent::Control => true,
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
    S: futures_util::Stream<Item = Result<StreamMessage, std::io::Error>> + Unpin,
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

#[derive(Default)]
struct TerminalExitObservation {
    ended: bool,
    closed: bool,
}

async fn record_next_exit(
    ws: &mut TestWebTransport,
    observation: &mut TerminalExitObservation,
) -> bool {
    match next_socket_event(ws, Duration::from_millis(500)).await {
        SocketEvent::Frame(TerminalServerFrame::Ended) => {
            observation.ended = true;
            true
        }
        SocketEvent::Closed => {
            observation.closed = true;
            false
        }
        SocketEvent::Frame(_)
        | SocketEvent::InvalidFrame(_)
        | SocketEvent::Control
        | SocketEvent::TimedOut => true,
    }
}

async fn observe_terminal_exit(ws: &mut TestWebTransport) -> TerminalExitObservation {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
    let mut observation = TerminalExitObservation::default();
    while tokio::time::Instant::now() < deadline && record_next_exit(ws, &mut observation).await {}
    observation
}

async fn flood_input(ws: &mut TestWebTransport, encoded: &[u8]) {
    for _ in 0..512 {
        if ws
            .send(StreamMessage::binary(encoded.to_vec()))
            .await
            .is_err()
        {
            return;
        }
    }
}

async fn wait_for_socket_close(ws: &mut TestWebTransport) -> bool {
    loop {
        match ws.next().await {
            Some(Ok(StreamMessage::Close(_)) | Err(_)) | None => return true,
            Some(Ok(_)) => {}
        }
    }
}

async fn echo_roundtrip_with_default_bound(port: u16) -> Result<(), String> {
    echo_roundtrip(port, Duration::from_secs(10)).await
}

async fn run_echo_batch(port: u16) {
    let mut tasks = tokio::task::JoinSet::new();
    for _ in 0..16 {
        tasks.spawn(echo_roundtrip_with_default_bound(port));
    }
    while let Some(result) = tasks.join_next().await {
        result.unwrap().unwrap();
    }
}

async fn wait_for_child_baseline(parent_pid: u32, baseline: &[u32], round: usize) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while direct_child_pids(parent_pid) != baseline {
        assert!(
            tokio::time::Instant::now() < deadline,
            "round {round} leaked children"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

async fn run_concurrent_echo_round(port: u16, parent_pid: u32, baseline: &[u32], round: usize) {
    run_echo_batch(port).await;
    wait_for_child_baseline(parent_pid, baseline, round).await;
}

async fn receive_handshake(ws: &mut TestWebTransport) -> Result<TerminalServerFrame, String> {
    match ws.next().await {
        Some(Ok(StreamMessage::Binary(encoded))) => decode_terminal_server_frame(encoded)
            .map_err(|error| format!("handshake decode failed: {error}")),
        Some(Ok(message)) => Err(format!("unexpected handshake frame: {message:?}")),
        Some(Err(error)) => Err(format!("handshake receive failed: {error}")),
        None => Err("socket closed before handshake".to_string()),
    }
}

async fn append_next_echo_output(
    ws: &mut TestWebTransport,
    output: &mut Vec<u8>,
) -> Result<bool, String> {
    match next_socket_event(ws, Duration::from_millis(300)).await {
        SocketEvent::Frame(TerminalServerFrame::Output(data)) => {
            output.extend_from_slice(data.as_bytes());
            Ok(true)
        }
        SocketEvent::InvalidFrame(error) => Err(format!("output decode failed: {error}")),
        SocketEvent::Frame(_) | SocketEvent::Control => Ok(true),
        SocketEvent::Closed | SocketEvent::TimedOut => Ok(false),
    }
}

async fn collect_echo_output(
    ws: &mut TestWebTransport,
    bound: Duration,
) -> Result<Vec<u8>, String> {
    let deadline = tokio::time::Instant::now() + bound;
    let mut output = Vec::new();
    while tokio::time::Instant::now() < deadline
        && !output.contains(&b'x')
        && append_next_echo_output(ws, &mut output).await?
    {}
    Ok(output)
}

async fn collect_until_terminal_ready<S>(ws: &mut S, ready: &str) -> Vec<u8>
where
    S: futures_util::Stream<Item = Result<StreamMessage, std::io::Error>> + Unpin,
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

fn assert_terminal_lifecycle(
    settings: mimux_wire::pb::SystemSettings,
    configured: TerminalShellLifecycle,
    active: TerminalShellLifecycle,
) {
    assert_eq!(
        settings.configured_terminal_shell_lifecycle,
        i32::from(configured)
    );
    assert_eq!(settings.active_terminal_shell_lifecycle, i32::from(active));
}

async fn assert_direct_shell_directory(ws: &mut TestWebTransport, directory: &Path) {
    send_terminal_input(ws, b"pwd\n".to_vec()).await;
    let expected_directory = directory.to_string_lossy().into_owned();
    let output = collect_terminal_output(
        ws,
        Duration::from_secs(3),
        Duration::from_millis(300),
        TimeoutAction::Continue,
        |output| String::from_utf8_lossy(output).contains(&expected_directory),
    )
    .await;
    assert!(
        String::from_utf8_lossy(&output).contains(&expected_directory),
        "direct shell did not start in the project directory: {output:?}"
    );
}

async fn assert_missing_direct_shell_target_is_not_treated_as_mux_session(
    channel: Channel,
    port: u16,
    data_root: &Path,
) {
    ProjectServiceClient::new(channel.clone())
        .create_project(CreateProjectRequest {
            profile_id: None,
            terminal_layout: None,
            upload_directory: None,
            project_id: "MISS".to_owned(),
            display_name: "Missing".to_owned(),
            directory: data_root
                .join("missing-project")
                .to_string_lossy()
                .into_owned(),
            mux_session_name: "missing".to_owned(),
            color: None,
            viewable_extensions: vec!["md".to_owned()],
            file_ignore_mode: mimux_wire::pb::ProjectFileIgnoreMode::GitIgnore.into(),
            push_notifications: None,
        })
        .await
        .unwrap();
    let error = TerminalSessionServiceClient::new(channel)
        .check_terminal_session(CheckTerminalSessionRequest {
            session_name: "missing".to_owned(),
        })
        .await
        .unwrap_err();
    assert_eq!(error.code(), tonic::Code::Unavailable);

    let mut ws = connect_terminal(port).await;
    send_named_hello(&mut ws, "missing").await;
    assert_eq!(
        next_server_frame(&mut ws).await,
        TerminalServerFrame::Rejected {
            error: TerminalRejection::OpenFailed,
        }
    );
}

struct DirectShellServer {
    process: support::ServerProcess,
    channel: Channel,
}

impl DirectShellServer {
    fn port(&self) -> u16 {
        self.process.port()
    }
}

async fn spawn_direct_shell_server(
    cwd: &Path,
    project_directory: &Path,
    executable_directory: &Path,
) -> DirectShellServer {
    let server = support::spawn_on_free_port(|port| {
        common::spawn_server_from_settings(port, cwd, executable_directory)
    });
    let channel = support::connect(server.port()).await;
    ProjectServiceClient::new(channel.clone())
        .create_project(CreateProjectRequest {
            profile_id: None,
            terminal_layout: None,
            upload_directory: None,
            project_id: "WORK".to_owned(),
            display_name: "Work".to_owned(),
            directory: project_directory.to_string_lossy().into_owned(),
            mux_session_name: "work".to_owned(),
            color: None,
            viewable_extensions: vec!["md".to_owned()],
            file_ignore_mode: mimux_wire::pb::ProjectFileIgnoreMode::GitIgnore.into(),
            push_notifications: None,
        })
        .await
        .unwrap();
    let mut settings = SystemSettingsServiceClient::new(channel);
    let initial = settings
        .get_system_settings(GetSystemSettingsRequest {})
        .await
        .unwrap()
        .into_inner()
        .settings
        .unwrap();
    assert_terminal_lifecycle(
        initial,
        TerminalShellLifecycle::Shell,
        TerminalShellLifecycle::Shell,
    );
    let saved = settings
        .set_terminal_shell_lifecycle(SetTerminalShellLifecycleRequest {
            terminal_shell_lifecycle: i32::from(TerminalShellLifecycle::Tmux),
        })
        .await
        .unwrap()
        .into_inner()
        .settings
        .unwrap();
    assert_terminal_lifecycle(
        saved,
        TerminalShellLifecycle::Tmux,
        TerminalShellLifecycle::Shell,
    );
    let saved = settings
        .set_terminal_shell_lifecycle(SetTerminalShellLifecycleRequest {
            terminal_shell_lifecycle: i32::from(TerminalShellLifecycle::Shell),
        })
        .await
        .unwrap()
        .into_inner()
        .settings
        .unwrap();
    assert_terminal_lifecycle(
        saved,
        TerminalShellLifecycle::Shell,
        TerminalShellLifecycle::Shell,
    );
    drop(settings);

    let process =
        server.restart(|port| common::spawn_server_from_settings(port, cwd, executable_directory));
    let channel = support::connect(process.port()).await;
    let active = SystemSettingsServiceClient::new(channel.clone())
        .get_system_settings(GetSystemSettingsRequest {})
        .await
        .unwrap()
        .into_inner()
        .settings
        .unwrap();
    assert_terminal_lifecycle(
        active,
        TerminalShellLifecycle::Shell,
        TerminalShellLifecycle::Shell,
    );
    DirectShellServer { process, channel }
}

async fn assert_direct_shell_reconnect_preserves_state(
    server: &DirectShellServer,
    project_directory: &Path,
) {
    let mut ws = connect_terminal(server.port()).await;
    send_named_hello(&mut ws, "work").await;
    assert_eq!(
        next_server_frame(&mut ws).await,
        TerminalServerFrame::Hello {
            reconnect_policy: TerminalReconnectPolicy::Automatic,
            stream_state: mimux_wire::terminal::TerminalStreamState::Continued,
            resume_probe_supported: true,
        }
    );
    assert_direct_shell_directory(&mut ws, project_directory).await;
    send_terminal_input(
        &mut ws,
        b"export MIMUX_RECONNECT_MARKER=preserved; printf 'MIMUX_SET\\n'\n".to_vec(),
    )
    .await;
    let initialized = collect_terminal_output(
        &mut ws,
        Duration::from_secs(3),
        Duration::from_millis(300),
        TimeoutAction::Continue,
        |output| String::from_utf8_lossy(output).contains("MIMUX_SET"),
    )
    .await;
    assert!(String::from_utf8_lossy(&initialized).contains("MIMUX_SET"));
    ws.close().await.unwrap();

    let available = TerminalSessionServiceClient::new(server.channel.clone())
        .list_terminal_sessions(ListTerminalSessionsRequest {})
        .await
        .unwrap()
        .into_inner()
        .session_names;
    assert_eq!(available, ["work"]);

    let mut reconnected = connect_terminal(server.port()).await;
    send_named_hello(&mut reconnected, "work").await;
    assert_eq!(
        next_server_frame(&mut reconnected).await,
        TerminalServerFrame::Hello {
            reconnect_policy: TerminalReconnectPolicy::Automatic,
            stream_state: mimux_wire::terminal::TerminalStreamState::Continued,
            resume_probe_supported: true,
        }
    );
    send_terminal_input(
        &mut reconnected,
        b"printf 'MIMUX_RECONNECTED=%s\\n' \"$MIMUX_RECONNECT_MARKER\"\n".to_vec(),
    )
    .await;
    let output = collect_terminal_output(
        &mut reconnected,
        Duration::from_secs(3),
        Duration::from_millis(300),
        TimeoutAction::Continue,
        |output| String::from_utf8_lossy(output).contains("MIMUX_RECONNECTED=preserved"),
    )
    .await;
    assert!(
        String::from_utf8_lossy(&output).contains("MIMUX_RECONNECTED=preserved"),
        "direct shell state was lost across WebTransport reconnect: {output:?}"
    );
}

#[tokio::test]
async fn global_shell_lifecycle_preserves_named_sessions_across_websocket_reconnects() {
    let cwd = tempfile::tempdir().unwrap();
    let project_directory = cwd.path().join("managed-project");
    std::fs::create_dir(&project_directory).unwrap();
    let (tmux_stub, tmux_path) = common::stub_tmux_marks_calls();
    let tmux_marker = tmux_path.parent().unwrap().join("called");

    let server = spawn_direct_shell_server(cwd.path(), &project_directory, tmux_stub.path()).await;
    let available = TerminalSessionServiceClient::new(server.channel.clone())
        .list_terminal_sessions(ListTerminalSessionsRequest {})
        .await
        .unwrap()
        .into_inner()
        .session_names;
    assert!(available.is_empty());

    assert_missing_direct_shell_target_is_not_treated_as_mux_session(
        server.channel.clone(),
        server.port(),
        cwd.path(),
    )
    .await;
    assert_direct_shell_reconnect_preserves_state(&server, &project_directory).await;
    assert!(!tmux_marker.exists(), "shell lifecycle invoked tmux");
}

#[tokio::test]
async fn lan_switches_preserve_direct_shell_process_and_state() {
    use mimux_wire::pb::{
        DisableLanAccessRequest, EnableLanAccessRequest, GetConnectionStatusRequest,
        connection_service_client::ConnectionServiceClient,
    };
    let cwd = tempfile::tempdir().unwrap();
    let project = cwd.path().join("project");
    std::fs::create_dir(&project).unwrap();
    let (tmux_stub, _) = common::stub_tmux_marks_calls();
    let server = spawn_direct_shell_server(cwd.path(), &project, tmux_stub.path()).await;
    let mut socket = connect_named_terminal(server.port(), "work").await;
    send_terminal_input(&mut socket, b"export MIMUX_LAN_MARKER=preserved; sleep 120 & printf 'MIMUX_LAN_STATE=%s,%s,%s\\n' \"$$\" \"$!\" \"$PWD\"\n".to_vec()).await;
    let initial = collect_terminal_output(
        &mut socket,
        Duration::from_secs(3),
        Duration::from_millis(300),
        TimeoutAction::Continue,
        |output| direct_shell_state(output, &project).is_some(),
    )
    .await;
    let marker = direct_shell_state(&initial, &project).unwrap();
    let mut controls = ConnectionServiceClient::new(server.channel.clone());
    controls
        .enable_lan_access(EnableLanAccessRequest { port: None })
        .await
        .unwrap();
    let port = u16::try_from(
        controls
            .get_connection_status(GetConnectionStatusRequest {})
            .await
            .unwrap()
            .into_inner()
            .lan
            .unwrap()
            .port,
    )
    .unwrap();
    socket.close().await.unwrap();
    let mut lan = connect_named_terminal(port, "work").await;
    send_terminal_input(
        &mut lan,
        b"kill -0 \"$!\" && printf 'MIMUX_LAN_CHECK=%s,%s,%s,%s\\n' \"$$\" \"$!\" \"$PWD\" \"$MIMUX_LAN_MARKER\"\n"
            .to_vec(),
    )
    .await;
    let expected = format!("MIMUX_LAN_CHECK={marker},preserved");
    let checked = collect_terminal_output(
        &mut lan,
        Duration::from_secs(3),
        Duration::from_millis(300),
        TimeoutAction::Continue,
        |output| String::from_utf8_lossy(output).contains(&expected),
    )
    .await;
    assert!(String::from_utf8_lossy(&checked).contains(&expected));
    controls
        .disable_lan_access(DisableLanAccessRequest {})
        .await
        .unwrap();
    let mut reconnected = connect_named_terminal(server.port(), "work").await;
    send_terminal_input(
        &mut reconnected,
        b"kill -0 \"$!\" && printf 'MIMUX_LAN_CHECK=%s,%s,%s,%s\\n' \"$$\" \"$!\" \"$PWD\" \"$MIMUX_LAN_MARKER\"\n"
            .to_vec(),
    )
    .await;
    let checked = collect_terminal_output(
        &mut reconnected,
        Duration::from_secs(3),
        Duration::from_millis(300),
        TimeoutAction::Continue,
        |output| String::from_utf8_lossy(output).contains(&expected),
    )
    .await;
    assert!(String::from_utf8_lossy(&checked).contains(&expected));
}

#[tokio::test]
async fn direct_shell_quick_read_detects_output_after_directory_changes_without_tmux() {
    let cwd = tempfile::tempdir().unwrap();
    let project = cwd.path().join("project");
    let nested = project.join("nested");
    std::fs::create_dir_all(&nested).unwrap();
    let (tmux_stub, _) = common::stub_tmux_marks_calls();
    let server = spawn_direct_shell_server(cwd.path(), &project, tmux_stub.path()).await;
    let mut ws = connect_named_terminal(server.port(), "work").await;
    assert!(next_recent_files(&mut ws).await.is_empty());

    for (directory, command) in [
        (&project, "printf 'note.md\\n'\n"),
        (&nested, "cd nested\nprintf 'note.md\\n'\n"),
    ] {
        let file = directory.join("note.md");
        std::fs::write(&file, "quick read\n").unwrap();
        send_terminal_input(&mut ws, command.as_bytes().to_vec()).await;
        let files = next_recent_files(&mut ws).await;
        assert_eq!(files.iter().next().unwrap().as_path(), file);
    }

    ws.close().await.unwrap();
    assert!(
        !tmux_stub.path().join("called").exists(),
        "quick read invoked tmux for a direct shell"
    );
}

#[tokio::test]
async fn direct_shell_session_creation_starts_each_selected_project_shell() {
    let cwd = tempfile::tempdir().unwrap();
    let project_directory = cwd.path().join("managed-project");
    std::fs::create_dir(&project_directory).unwrap();
    let (tmux_stub, tmux_path) = common::stub_tmux_marks_calls();
    let tmux_marker = tmux_path.parent().unwrap().join("called");
    let server = spawn_direct_shell_server(cwd.path(), &project_directory, tmux_stub.path()).await;

    ProjectServiceClient::new(server.channel.clone())
        .create_project_terminal_sessions(CreateProjectTerminalSessionsRequest {
            project_id: "WORK".to_owned(),
            session_names: vec!["work-2".to_owned(), "work-1".to_owned()],
        })
        .await
        .unwrap();

    let available = TerminalSessionServiceClient::new(server.channel.clone())
        .list_terminal_sessions(ListTerminalSessionsRequest {})
        .await
        .unwrap()
        .into_inner()
        .session_names;
    assert_eq!(available, ["work-1", "work-2"]);
    for session_name in ["work-1", "work-2"] {
        let mut ws = connect_named_terminal(server.port(), session_name).await;
        assert_direct_shell_directory(&mut ws, &project_directory).await;
        ws.close().await.unwrap();
    }
    assert!(!tmux_marker.exists(), "shell session creation invoked tmux");
}

#[tokio::test]
async fn deleting_a_direct_shell_ends_its_attachment_and_preserves_other_sessions() {
    let cwd = tempfile::tempdir().unwrap();
    let project_directory = cwd.path().join("managed-project");
    std::fs::create_dir(&project_directory).unwrap();
    let (tmux_stub, _) = common::stub_tmux_marks_calls();
    let server = spawn_direct_shell_server(cwd.path(), &project_directory, tmux_stub.path()).await;
    let mut first = connect_named_terminal(server.port(), "work-1").await;
    let mut second = connect_named_terminal(server.port(), "work-2").await;
    assert_direct_shell_directory(&mut first, &project_directory).await;
    assert_direct_shell_directory(&mut second, &project_directory).await;
    send_terminal_input(
        &mut first,
        b"printf '__SESSION_%s__\\n' BUSY; sleep 60\n".to_vec(),
    )
    .await;
    collect_until_terminal_ready(&mut first, "__SESSION_BUSY__").await;
    let mut client = TerminalSessionServiceClient::new(server.channel.clone());
    let invalid = client
        .delete_terminal_session(DeleteTerminalSessionRequest {
            session_name: String::new(),
        })
        .await
        .unwrap_err();
    assert_eq!(invalid.code(), tonic::Code::InvalidArgument);
    client
        .delete_terminal_session(DeleteTerminalSessionRequest {
            session_name: "work-1".to_owned(),
        })
        .await
        .unwrap();
    let available = client
        .list_terminal_sessions(ListTerminalSessionsRequest {})
        .await
        .unwrap()
        .into_inner()
        .session_names;
    assert_eq!(available, ["work-2"]);
    let missing = client
        .delete_terminal_session(DeleteTerminalSessionRequest {
            session_name: "work-1".to_owned(),
        })
        .await
        .unwrap_err();
    assert_eq!(missing.code(), tonic::Code::NotFound);
    assert_direct_shell_directory(&mut second, &project_directory).await;
    second.close().await.unwrap();
    let ended = tokio::time::timeout(Duration::from_secs(5), async {
        while first
            .next()
            .await
            .is_some_and(|message| !matches!(message, Ok(StreamMessage::Close(_)) | Err(_)))
        {
        }
    })
    .await;
    assert!(ended.is_ok(), "deleted shell attachment remained open");
}

#[tokio::test]
async fn deleting_a_tmux_session_uses_its_exact_name() {
    use std::os::unix::fs::PermissionsExt;

    let cwd = tempfile::tempdir().unwrap();
    let tools = tempfile::tempdir().unwrap();
    let executable = tools.path().join("tmux");
    std::fs::write(
        &executable,
        r#"#!/bin/sh
state="$(dirname "$0")/deleted"
case "$*" in
  'list-sessions -F #{session_name}:#{session_attached}')
    test -f "$state" || printf 'itest:0\n'
    printf 'itest-other:0\n' ;;
  'has-session -t =itest') test ! -f "$state" ;;
  'kill-session -t =itest') touch "$state" ;;
  *) exit 64 ;;
esac
"#,
    )
    .unwrap();
    std::fs::set_permissions(&executable, std::fs::Permissions::from_mode(0o755)).unwrap();
    let server = support::spawn_on_free_port(|port| {
        common::spawn_server_with_mux(port, cwd.path(), "tmux", tools.path())
    });
    let mut client = TerminalSessionServiceClient::new(support::connect(server.port()).await);
    client
        .delete_terminal_session(DeleteTerminalSessionRequest {
            session_name: "itest".to_owned(),
        })
        .await
        .unwrap();
    let available = client
        .list_terminal_sessions(ListTerminalSessionsRequest {})
        .await
        .unwrap()
        .into_inner()
        .session_names;
    assert_eq!(available, ["itest-other"]);
    let missing = client
        .delete_terminal_session(DeleteTerminalSessionRequest {
            session_name: "itest".to_owned(),
        })
        .await
        .unwrap_err();
    assert_eq!(missing.code(), tonic::Code::NotFound);
}

#[tokio::test]
async fn tmux_named_session_bridges_the_real_server_boundary() {
    let mux = common::strict_tmux();
    let cwd = tempfile::tempdir().unwrap();
    let server = support::spawn_on_free_port(|port| {
        common::spawn_server_with_mux(port, cwd.path(), "tmux", mux.path())
    });

    let mut ws = connect_terminal(server.port()).await;
    send_named_hello(&mut ws, "itest").await;
    assert_eq!(
        next_server_frame(&mut ws).await,
        TerminalServerFrame::Hello {
            reconnect_policy: TerminalReconnectPolicy::Automatic,
            stream_state: mimux_wire::terminal::TerminalStreamState::Fresh,
            resume_probe_supported: true,
        }
    );

    send_terminal_input(&mut ws, b"hello\n".to_vec()).await;
    let output = collect_until_terminal_ready(&mut ws, "TMUX_EXISTING_READY").await;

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
async fn invalid_session_name_closes_with_a_protocol_error() {
    let mux = common::strict_tmux();
    let cwd = tempfile::tempdir().unwrap();
    let server = support::spawn_on_free_port(|port| {
        common::spawn_server_with_mux(port, cwd.path(), "tmux", mux.path())
    });
    let mut ws = connect_terminal(server.port()).await;
    let invalid = mimux_wire::pb::TerminalClientFrame {
        payload: Some(mimux_wire::pb::terminal_client_frame::Payload::Hello(
            mimux_wire::pb::TerminalClientHello {
                target: Some(mimux_wire::pb::terminal_client_hello::Target::SessionName(
                    "bad name".to_owned(),
                )),
                dimensions: Some(mimux_wire::pb::TerminalDimensions {
                    columns: 120,
                    rows: 40,
                }),
            },
        )),
    }
    .encode_to_vec();
    ws.send(StreamMessage::binary(invalid)).await.unwrap();

    let close = ws.next().await.unwrap().unwrap();
    let close = match close {
        StreamMessage::Close(Some(close)) => Some(close),
        _ => None,
    }
    .unwrap();
    assert_eq!(close.code, 1002);
}

#[tokio::test]
async fn malformed_first_frame_closes_with_a_protocol_error() {
    let tmp = tempfile::tempdir().unwrap();
    let server = support::spawn_on_free_port(|port| {
        common::spawn_server(port, tmp.path(), common::stub_tmux_empty())
    });
    let mut ws = connect_terminal(server.port()).await;

    ws.send(StreamMessage::binary(vec![0x80])).await.unwrap();

    assert_eq!(next_close_code(&mut ws).await, 1002);
}

#[tokio::test]
async fn text_first_frame_closes_with_a_protocol_error() {
    let tmp = tempfile::tempdir().unwrap();
    let server = support::spawn_on_free_port(|port| {
        common::spawn_server(port, tmp.path(), common::stub_tmux_empty())
    });
    let mut ws = connect_terminal(server.port()).await;

    ws.send(StreamMessage::Error(mimux_wire::pb::StreamError::default()))
        .await
        .unwrap();

    assert_eq!(next_close_code(&mut ws).await, 1002);
}

#[tokio::test]
async fn input_before_hello_closes_with_a_protocol_error() {
    let tmp = tempfile::tempdir().unwrap();
    let server = support::spawn_on_free_port(|port| {
        common::spawn_server(port, tmp.path(), common::stub_tmux_empty())
    });
    let mut ws = connect_terminal(server.port()).await;

    send_terminal_input(&mut ws, b"too early".to_vec()).await;

    assert_eq!(next_close_code(&mut ws).await, 1002);
}

#[tokio::test]
async fn duplicate_hello_closes_with_a_protocol_error() {
    let tmp = tempfile::tempdir().unwrap();
    let server = support::spawn_on_free_port(|port| {
        common::spawn_server(port, tmp.path(), common::stub_tmux_empty())
    });
    let mut ws = connect_named_terminal(server.port(), mimux_server::ECHO_TERM).await;

    send_named_hello(&mut ws, mimux_server::ECHO_TERM).await;

    assert_eq!(next_close_code(&mut ws).await, 1002);
}

#[tokio::test]
async fn missing_hello_times_out_with_a_protocol_error() {
    let tmp = tempfile::tempdir().unwrap();
    let server = support::spawn_on_free_port(|port| {
        common::spawn_server(port, tmp.path(), common::stub_tmux_empty())
    });
    let mut ws = connect_terminal(server.port()).await;

    let close_code = tokio::time::timeout(Duration::from_secs(7), next_close_code(&mut ws))
        .await
        .unwrap();

    assert_eq!(close_code, 1002);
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

    let collected = collect_terminal_output(
        &mut ws,
        Duration::from_millis(1500),
        Duration::from_millis(300),
        TimeoutAction::Stop,
        |_| false,
    )
    .await;

    let output = String::from_utf8_lossy(&collected);

    // A named live session must use a non-starting attach command instead of the picker bridge's
    // attach-or-create command.
    assert!(
        output.contains("-N attach-session -t =itest")
            && !output.contains("new-session -A -s itest"),
        "expected createless tmux args marker in output (proves resolved session_name attach), got: {output:?}"
    );
    assert!(
        output.contains("hello"),
        "expected 'hello' echo in PTY bridge output, got: {output:?}"
    );

    let _ = ws.close().await;
}

#[tokio::test]
async fn named_terminal_detects_files_and_replays_session_history_after_reconnect() {
    let tmp = tempfile::tempdir().unwrap();
    let detected_path = tmp.path().join("agent-note.md");
    std::fs::write(&detected_path, "quick read\n").unwrap();
    let tmux = common::stub_tmux_echo_args();
    let tmux = tmux.to_str().unwrap();
    let server = support::spawn_on_free_port(|port| common::spawn_server(port, tmp.path(), tmux));
    let mut ws = connect_named_terminal(server.port(), "itest").await;

    assert!(next_recent_files(&mut ws).await.is_empty());
    send_terminal_input(
        &mut ws,
        format!("{}\n", detected_path.display()).into_bytes(),
    )
    .await;

    let detected = next_recent_files(&mut ws).await;
    assert_eq!(
        detected.iter().map(ToString::to_string).collect::<Vec<_>>(),
        [detected_path.to_string_lossy()]
    );
    ws.close().await.unwrap();
    drop(ws);

    let mut reconnected = connect_named_terminal(server.port(), "itest").await;
    assert_eq!(next_recent_files(&mut reconnected).await, detected);
    let _ = reconnected.close().await;
}

#[tokio::test]
async fn quick_read_does_not_feed_back_when_viewing_the_default_server_log() {
    use std::os::unix::fs::PermissionsExt;

    let tmp = tempfile::tempdir().unwrap();
    let tmux = tmp.path().join("tmux");
    std::fs::write(
        &tmux,
        r#"#!/bin/sh
case "$*" in
  'has-session -t =itest') exit 0 ;;
  '-N attach-session -t =itest')
    stty -echo
    printf 'seed.md\n'
    exec tail -n 0 -f "$XDG_STATE_HOME/mimux/logs/mimux-server.jsonl" ;;
  'display-message -p -t =itest: #{pane_current_path}')
    printf 'lookup\n' >> directory-queries
    pwd ;;
  *) exit 64 ;;
esac
"#,
    )
    .unwrap();
    std::fs::set_permissions(&tmux, std::fs::Permissions::from_mode(0o755)).unwrap();
    let queries = tmp.path().join("directory-queries");
    std::fs::write(&queries, "").unwrap();
    std::fs::write(tmp.path().join("seed.md"), "seed\n").unwrap();
    let server = support::spawn_on_free_port(|port| {
        common::spawn_server(port, tmp.path(), tmux.to_str().unwrap())
    });
    let mut ws = connect_named_terminal(server.port(), "itest").await;
    assert!(next_recent_files(&mut ws).await.is_empty());
    assert_eq!(next_recent_files(&mut ws).await.len(), 1);
    // Keep consuming the live log for several detection batches after the sole seed output.
    collect_terminal_output(
        &mut ws,
        Duration::from_secs(5),
        Duration::from_millis(200),
        TimeoutAction::Continue,
        |_| false,
    )
    .await;
    let calls = std::fs::read_to_string(&queries).unwrap().lines().count();
    assert_eq!(
        calls, 1,
        "directory inspection logs triggered {calls} lookups"
    );
    let _ = ws.close().await;
}

#[tokio::test]
async fn quick_read_coalesces_redraws_and_refreshes_the_working_directory() {
    use std::os::unix::fs::PermissionsExt;

    let tmp = tempfile::tempdir().unwrap();
    let tmux = tmp.path().join("tmux");
    std::fs::write(
        &tmux,
        r#"#!/bin/sh
case "$*" in
  'has-session -t =itest') exit 0 ;;
  '-N attach-session -t =itest') stty -echo; exec cat ;;
  'display-message -p -t =itest: #{pane_current_path}')
    printf 'lookup\n' >> directory-queries
    cat pane-directory ;;
  *) exit 64 ;;
esac
"#,
    )
    .unwrap();
    std::fs::set_permissions(&tmux, std::fs::Permissions::from_mode(0o755)).unwrap();
    let queries = tmp.path().join("directory-queries");
    std::fs::write(&queries, "").unwrap();
    let server = support::spawn_on_free_port(|port| {
        common::spawn_server(port, tmp.path(), tmux.to_str().unwrap())
    });
    let mut ws = connect_named_terminal(server.port(), "itest").await;
    assert!(next_recent_files(&mut ws).await.is_empty());

    for (index, directory) in ["first", "second"].into_iter().enumerate() {
        let directory = tmp.path().join(directory);
        std::fs::create_dir(&directory).unwrap();
        let first = directory.join("first.md");
        let second = directory.join("second.md");
        std::fs::write(&first, "first\n").unwrap();
        std::fs::write(&second, "second\n").unwrap();
        std::fs::write(
            tmp.path().join("pane-directory"),
            format!("{}\n", directory.display()),
        )
        .unwrap();
        send_terminal_input(
            &mut ws,
            "missing.log first.md second.md first.md\n"
                .repeat(60)
                .into_bytes(),
        )
        .await;

        let files = next_recent_files(&mut ws).await;
        assert_eq!(
            files
                .iter()
                .take(2)
                .map(RecentFilePath::as_path)
                .collect::<Vec<_>>(),
            [first.as_path(), second.as_path()]
        );
        assert_eq!(
            std::fs::read_to_string(&queries).unwrap().lines().count(),
            index + 1,
            "each redraw burst must share one fresh directory lookup"
        );
    }
    let started = tokio::time::Instant::now();
    let mut redraws = tokio::time::interval(Duration::from_millis(25));
    while started.elapsed() < Duration::from_secs(3) {
        tokio::select! {
            _ = redraws.tick() => {
                send_terminal_input(&mut ws, b"missing.log first.md second.md first.md\n".to_vec()).await;
            }
            _ = next_server_frame(&mut ws) => {}
        }
    }
    let calls = std::fs::read_to_string(&queries).unwrap().lines().count() - 2;
    assert!(
        (2..=3).contains(&calls),
        "continuous redraws caused {calls} lookups in three seconds"
    );
    ws.close().await.unwrap();
}

#[tokio::test]
async fn echo_term_bridges_without_resolving_or_touching_tmux() {
    // The marker catches both session-resolution and process-spawn calls.
    let (marker_dir, tmux) = common::stub_tmux_marks_calls();
    let tmp = tempfile::tempdir().unwrap();
    let server = support::spawn_on_free_port(|port| {
        common::spawn_server(port, tmp.path(), tmux.to_str().unwrap())
    });

    let mut ws = connect_named_terminal(server.port(), mimux_server::ECHO_TERM).await;

    send_terminal_input(&mut ws, b"hi\n".to_vec()).await;

    let collected = collect_terminal_output(
        &mut ws,
        Duration::from_secs(1),
        Duration::from_millis(300),
        TimeoutAction::Stop,
        |_| false,
    )
    .await;
    let output = String::from_utf8_lossy(&collected);
    assert!(
        output.contains("hi"),
        "expected 'hi' echo through the hermetic cat PTY, got: {output:?}"
    );

    assert!(
        !marker_dir.path().join("called").exists(),
        "echo terminal must never invoke tmux (resolution or spawn)"
    );

    let _ = ws.close().await;
}

/// Verifies that client close kills and reaps the PTY child.
/// Worker saturation is covered separately because child exit precedes the blocking reader join.
#[tokio::test]
async fn echo_term_teardown_kills_and_reaps_child() {
    let (marker_dir, tmux) = common::stub_tmux_marks_calls();
    let tmp = tempfile::tempdir().unwrap();
    let server = support::spawn_on_free_port(|port| {
        common::spawn_server(port, tmp.path(), tmux.to_str().unwrap())
    });
    let server_pid = server.pid();

    let mut ws = connect_named_terminal(server.port(), mimux_server::ECHO_TERM).await;

    // Confirm the child is serving before measuring teardown.
    send_terminal_input(&mut ws, b"hi\n".to_vec()).await;

    let collected = collect_terminal_output(
        &mut ws,
        Duration::from_secs(1),
        Duration::from_millis(300),
        TimeoutAction::Stop,
        |output| String::from_utf8_lossy(output).contains("hi"),
    )
    .await;
    assert!(
        String::from_utf8_lossy(&collected).contains("hi"),
        "expected 'hi' echo before asserting teardown, got: {collected:?}"
    );

    let cat_pid = find_child_pid(server_pid, "cat").unwrap();

    let _ = ws.close().await;
    drop(ws);

    wait_for_process_exit(cat_pid, Duration::from_secs(5)).await;

    drop(marker_dir);
}

/// Verifies bounded teardown when a client stops reading.
/// Flooded echo output saturates the send path; the bridge must cancel and reap the child.
#[tokio::test]
async fn echo_term_teardown_survives_nondraining_client() {
    let tmp = tempfile::tempdir().unwrap();
    let server = support::spawn_on_free_port(|port| {
        common::spawn_server(port, tmp.path(), common::stub_tmux_empty())
    });
    let server_pid = server.pid();

    let mut ws = connect_named_terminal(server.port(), mimux_server::ECHO_TERM).await;

    // Establish a working bridge before applying backpressure.
    send_terminal_input(&mut ws, b"hi\n".to_vec()).await;
    let collected = collect_terminal_output(
        &mut ws,
        Duration::from_secs(1),
        Duration::from_millis(300),
        TimeoutAction::Stop,
        |output| output.contains(&b'i'),
    )
    .await;
    assert!(
        String::from_utf8_lossy(&collected).contains("hi"),
        "expected 'hi' echo before asserting backpressure teardown, got: {collected:?}"
    );

    let cat_pid = find_child_pid(server_pid, "cat").unwrap();

    // 32 MiB exceeds the 2 MiB PTY channel plus typical socket buffering.
    // Bound the flood because sender blockage is setup; child reaping is the assertion.
    let chunk = TerminalData::try_new(vec![b'x'; 64 * 1024]).unwrap();
    let encoded = encode_terminal_client_frame(&TerminalClientFrame::Input(chunk));
    let _ = tokio::time::timeout(Duration::from_secs(10), flood_input(&mut ws, &encoded)).await;

    wait_for_process_exit(cat_pid, Duration::from_secs(15)).await;
}

/// Detects reader-join deadlocks by closing more terminals than Tokio has workers.
/// A blocked join consumes one worker per round; the final round fails after worker exhaustion.
#[tokio::test]
async fn echo_term_teardown_survives_worker_saturation() {
    let tmp = tempfile::tempdir().unwrap();
    let server = support::spawn_on_free_port(|port| {
        common::spawn_server(port, tmp.path(), common::stub_tmux_empty())
    });
    let port = server.port();

    let rounds = std::thread::available_parallelism().map_or(1, std::num::NonZeroUsize::get) + 4;

    for _ in 0..rounds {
        echo_roundtrip(port, Duration::from_secs(2)).await.unwrap();
    }

    // A wider final bound distinguishes worker exhaustion from normal round latency.
    echo_roundtrip(port, Duration::from_secs(10)).await.unwrap();
}

#[tokio::test]
async fn echo_accepts_input_larger_than_read_buffer() {
    let tmp = tempfile::tempdir().unwrap();
    let server = support::spawn_on_free_port(|port| {
        common::spawn_server(port, tmp.path(), common::stub_tmux_empty())
    });
    let mut ws = connect_named_terminal(server.port(), mimux_server::ECHO_TERM).await;
    let payload = vec![b'x'; 64 * 1024];
    send_terminal_input(&mut ws, payload.clone()).await;
    let collected = collect_terminal_output(
        &mut ws,
        Duration::from_secs(10),
        Duration::from_millis(500),
        TimeoutAction::Continue,
        |output| output.len() >= payload.len(),
    )
    .await;
    assert!(collected.len() >= payload.len());

    send_terminal_input(&mut ws, b"done\n".to_vec()).await;
    let done_output = collect_terminal_output(
        &mut ws,
        Duration::from_secs(10),
        Duration::from_millis(500),
        TimeoutAction::Continue,
        |output| output.windows(5).any(|window| window == b"done\n"),
    )
    .await;
    assert!(
        done_output.windows(5).any(|window| window == b"done\n"),
        "socket did not remain usable after the large input"
    );
}

#[tokio::test]
async fn oversized_message_closes_socket_and_reaps_echo_child() {
    let tmp = tempfile::tempdir().unwrap();
    let server = support::spawn_on_free_port(|port| {
        common::spawn_server(port, tmp.path(), common::stub_tmux_empty())
    });
    let server_pid = server.pid();
    let mut ws = connect_named_terminal(server.port(), mimux_server::ECHO_TERM).await;
    let cat_pid = wait_for_child_pid(server_pid, "cat", Duration::from_secs(2))
        .await
        .unwrap();

    ws.send(StreamMessage::binary(vec![b'x'; 128 * 1024]))
        .await
        .unwrap();
    let closed = tokio::time::timeout(Duration::from_secs(5), wait_for_socket_close(&mut ws))
        .await
        .unwrap_or(false);
    assert!(closed, "oversized message did not close the socket");
    wait_for_process_exit(cat_pid, Duration::from_secs(5)).await;
    echo_roundtrip(server.port(), Duration::from_secs(10))
        .await
        .unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn concurrent_echo_rounds_return_children_to_baseline() {
    let tmp = tempfile::tempdir().unwrap();
    let server = support::spawn_on_free_port(|port| {
        common::spawn_server(port, tmp.path(), common::stub_tmux_empty())
    });
    let baseline = direct_child_pids(server.pid());
    for round in 0..10 {
        run_concurrent_echo_round(server.port(), server.pid(), &baseline, round).await;
    }
    echo_roundtrip(server.port(), Duration::from_secs(10))
        .await
        .unwrap();
}

/// Runs a bounded echo-terminal round trip and returns diagnostics to the saturation test.
async fn echo_roundtrip(port: u16, bound: Duration) -> Result<(), String> {
    let mut ws = tokio::time::timeout(bound, connect_terminal(port))
        .await
        .map_err(|_| "connect timed out".to_owned())?;

    let hello = TerminalClientFrame::Hello {
        target: TerminalTarget::Named(
            SessionName::try_new(mimux_server::ECHO_TERM)
                .map_err(|error| format!("invalid echo session name: {error}"))?,
        ),
        dimensions: TerminalDimensions::try_new(120, 40)
            .map_err(|error| format!("invalid terminal dimensions: {error}"))?,
    };
    ws.send(StreamMessage::binary(encode_terminal_client_frame(&hello)))
        .await
        .map_err(|e| format!("hello send failed: {e}"))?;

    let handshake = tokio::time::timeout(bound, receive_handshake(&mut ws))
        .await
        .map_err(|_| "handshake timed out".to_string())??;
    if handshake
        != (TerminalServerFrame::Hello {
            reconnect_policy: TerminalReconnectPolicy::Explicit,
            stream_state: mimux_wire::terminal::TerminalStreamState::Fresh,
            resume_probe_supported: true,
        })
    {
        return Err(format!("unexpected handshake response: {handshake:?}"));
    }

    let input = TerminalClientFrame::Input(
        TerminalData::try_new(b"x\n".to_vec())
            .map_err(|error| format!("invalid echo input: {error}"))?,
    );
    ws.send(StreamMessage::binary(encode_terminal_client_frame(&input)))
        .await
        .map_err(|e| format!("input send failed: {e}"))?;

    let collected = collect_echo_output(&mut ws, bound).await?;
    if !collected.contains(&b'x') {
        return Err(format!("no echo observed, got {collected:?}"));
    }

    let _ = ws.close().await;
    Ok(())
}

/// Finds the first direct child with `comm`, tolerating processes that exit during the `/proc`
/// scan.
fn find_child_pid(parent_pid: u32, comm: &str) -> Option<u32> {
    find_child_pids(parent_pid, comm).into_iter().next()
}

fn find_child_pids(parent_pid: u32, comm: &str) -> Vec<u32> {
    direct_child_pids(parent_pid)
        .into_iter()
        .filter(|pid| {
            std::fs::read_to_string(format!("/proc/{pid}/stat"))
                .ok()
                .and_then(|stat| {
                    let open = stat.find('(')?;
                    let close = stat.rfind(')')?;
                    Some(stat[open + 1..close] == *comm)
                })
                .unwrap_or(false)
        })
        .collect()
}

fn direct_child_pids(parent_pid: u32) -> Vec<u32> {
    let Ok(entries) = std::fs::read_dir("/proc") else {
        return Vec::new();
    };
    let mut children = Vec::new();
    for entry in entries.flatten() {
        let Some(pid) = entry
            .file_name()
            .to_str()
            .and_then(|s| s.parse::<u32>().ok())
        else {
            continue;
        };
        let Ok(stat) = std::fs::read_to_string(format!("/proc/{pid}/stat")) else {
            continue;
        };
        let Some(close) = stat.rfind(')') else {
            continue;
        };
        // Fields after "(comm) " are space-separated: state, ppid, ...
        let mut fields = stat[close + 2..].split_whitespace();
        let Some(_state) = fields.next() else {
            continue;
        };
        let Some(proc_ppid) = fields.next().and_then(|s| s.parse::<u32>().ok()) else {
            continue;
        };
        if proc_ppid == parent_pid {
            children.push(pid);
        }
    }
    children.sort_unstable();
    children
}

async fn wait_for_child_pid(parent_pid: u32, comm: &str, bound: Duration) -> Option<u32> {
    let deadline = tokio::time::Instant::now() + bound;
    loop {
        if let Some(pid) = find_child_pid(parent_pid, comm) {
            return Some(pid);
        }
        if tokio::time::Instant::now() >= deadline {
            return None;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

async fn wait_for_process_exit(pid: u32, bound: Duration) {
    let deadline = tokio::time::Instant::now() + bound;
    while proc_exists(pid) {
        assert!(
            tokio::time::Instant::now() < deadline,
            "child pid {pid} was not reaped"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

fn proc_exists(pid: u32) -> bool {
    std::path::Path::new(&format!("/proc/{pid}")).exists()
}

#[tokio::test]
async fn missing_tmux_session_is_rejected_without_opening_a_terminal() {
    let mux = common::strict_tmux();
    let tmp = tempfile::tempdir().unwrap();
    let server = support::spawn_on_free_port(|port| {
        common::spawn_server_with_mux(port, tmp.path(), "tmux", mux.path())
    });

    let mut ws = connect_terminal(server.port()).await;
    send_named_hello(&mut ws, "missing").await;

    assert_eq!(
        next_server_frame(&mut ws).await,
        TerminalServerFrame::Rejected {
            error: TerminalRejection::SessionNotFound {
                session_name: session_name("missing"),
            },
        }
    );
    assert!(matches!(
        ws.next().await,
        Some(Ok(StreamMessage::Close(_))) | None
    ));
}

#[tokio::test]
async fn unexpected_tmux_inspection_failure_is_operational_error() {
    let mux = common::strict_tmux();
    let tmp = tempfile::tempdir().unwrap();
    let server = support::spawn_on_free_port(|port| {
        common::spawn_server_with_mux(port, tmp.path(), "tmux", mux.path())
    });

    let mut ws = connect_terminal(server.port()).await;
    send_named_hello(&mut ws, "unexpected").await;

    assert_eq!(
        next_server_frame(&mut ws).await,
        TerminalServerFrame::Rejected {
            error: TerminalRejection::SessionInspectionFailed,
        }
    );
}

#[tokio::test]
async fn terminal_session_health_distinguishes_live_missing_and_unavailable() {
    let mux = common::strict_tmux();
    let tmp = tempfile::tempdir().unwrap();
    let server = support::spawn_on_free_port(|port| {
        common::spawn_server_with_mux(port, tmp.path(), "tmux", mux.path())
    });
    let channel = support::connect(server.port()).await;
    let mut client = TerminalSessionServiceClient::new(channel);

    let live = client
        .check_terminal_session(CheckTerminalSessionRequest {
            session_name: "itest".to_owned(),
        })
        .await
        .unwrap()
        .into_inner();
    assert!(live.live);

    let missing = client
        .check_terminal_session(CheckTerminalSessionRequest {
            session_name: "missing".to_owned(),
        })
        .await
        .unwrap()
        .into_inner();
    assert!(!missing.live);

    let unavailable = client
        .check_terminal_session(CheckTerminalSessionRequest {
            session_name: "unexpected".to_owned(),
        })
        .await
        .unwrap_err();
    assert_eq!(unavailable.code(), tonic::Code::Unavailable);
    assert_eq!(
        ErrorDetail::decode(unavailable.details()).unwrap().reason(),
        ErrorReason::TerminalUnavailable,
    );
}

fn direct_shell_state(output: &[u8], project: &std::path::Path) -> Option<String> {
    String::from_utf8_lossy(output).lines().find_map(|line| {
        let (_, value) = line.split_once("MIMUX_LAN_STATE=")?;
        let value = value.trim();
        let mut fields = value.split(',');
        fields.next()?.parse::<u32>().ok()?;
        fields.next()?.parse::<u32>().ok()?;
        (fields.next()? == project.to_str()? && fields.next().is_none()).then(|| value.to_owned())
    })
}
