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
use mimux_models::{RecentFilePath, RecentFiles, SessionName};
use mimux_wire::{
    pb::{
        CheckTerminalSessionRequest, CreateProjectTerminalSessionsRequest,
        DeleteTerminalSessionRequest, ErrorDetail, ErrorReason, GetSystemSettingsRequest,
        GetUploadFileConstraintsRequest, ListTerminalSessionsRequest,
        SetTerminalShellLifecycleRequest, TerminalShellLifecycle,
        file_service_client::FileServiceClient, project_service_client::ProjectServiceClient,
        system_settings_service_client::SystemSettingsServiceClient,
        terminal_session_service_client::TerminalSessionServiceClient,
    },
    terminal::{
        TerminalClientFrame, TerminalData, TerminalDimensions, TerminalHello,
        TerminalReconnectPolicy, TerminalRejection, TerminalServerFrame, TerminalTarget,
        TerminalVisibility, decode_terminal_server_frame, encode_terminal_client_frame,
        encode_terminal_hello,
    },
};
use prost::Message as _;
use support::Channel;

#[path = "terminal_endpoints/catalog.rs"]
mod catalog;
mod support;

/// A server whose tmux draws every session's pane in `WRK`, which holds `docs/spec.md`,
/// `docs/build.log`, and `docs/drafts`, beside a home holding `notes.md`. Session `work` belongs to
/// a project whose quick-read includes only Markdown, and `quiet` to one that disables it.
struct TerminalPathFixture {
    cwd: tempfile::TempDir,
    _tools: tempfile::TempDir,
    _server: support::ServerProcess,
    channel: Channel,
    work: PathBuf,
}

async fn terminal_path_fixture() -> TerminalPathFixture {
    use std::os::unix::fs::PermissionsExt as _;

    use mimux_models::{ProjectQuickReadMode, ViewableFileExtensions};

    let cwd = tempfile::tempdir().unwrap();
    let tools = tempfile::tempdir().unwrap();
    let work = cwd.path().join("WRK");
    std::fs::create_dir_all(work.join("docs/drafts")).unwrap();
    std::fs::write(work.join("docs/spec.md"), "# Spec").unwrap();
    std::fs::write(work.join("docs/build.log"), "").unwrap();
    std::fs::create_dir_all(cwd.path().join("home")).unwrap();
    std::fs::write(cwd.path().join("home/notes.md"), "").unwrap();
    let tmux = tools.path().join("tmux");
    std::fs::write(
        &tmux,
        format!(
            "#!/bin/sh\ncase \"$1\" in\n  \
             list-panes) printf '%s\\n' 'on bottom 0 1 0 0 79 23 {}' ;;\n  \
             *) exit 64 ;;\nesac\n",
            work.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&tmux, std::fs::Permissions::from_mode(0o755)).unwrap();
    let server = support::spawn_on_free_port(|port| {
        common::spawn_server_with_mux(port, cwd.path(), "tmux", tools.path())
    });
    let channel = support::connect(server.port()).await;
    let mut projects = ProjectServiceClient::new(channel.clone());
    for (id, session, mode) in [
        ("WRK", "work", ProjectQuickReadMode::Include),
        ("QUI", "quiet", ProjectQuickReadMode::Disabled),
    ] {
        let directory = cwd.path().join(id);
        std::fs::create_dir_all(&directory).unwrap();
        let mut project = support::new_project(id, id, &directory, session);
        project.quick_read_mode = mode;
        project.viewable_extensions =
            ViewableFileExtensions::try_new(vec!["md".to_owned()]).unwrap();
        projects
            .create_project(support::create_project_request(&project))
            .await
            .unwrap();
    }
    TerminalPathFixture {
        cwd,
        _tools: tools,
        _server: server,
        channel,
        work,
    }
}

#[tokio::test]
async fn terminal_paths_resolve_from_the_pane_under_the_cell_and_follow_quick_read_policy() {
    use mimux_wire::pb::{ResolveTerminalPathRequest, TerminalPath, TerminalPathKind};

    let fixture = terminal_path_fixture().await;
    let mut terminal = TerminalSessionServiceClient::new(fixture.channel.clone());
    let line = "see docs/spec.md, docs/build.log and docs/drafts. ~/notes.md";
    let mut resolve = async |session: &str, column| {
        terminal
            .resolve_terminal_path(ResolveTerminalPathRequest {
                session_name: session.to_owned(),
                host: None,
                row_cells: line.chars().map(String::from).collect(),
                column,
                row: 3,
            })
            .await
            .unwrap()
            .into_inner()
            .path
    };
    let path = |path: PathBuf, kind: TerminalPathKind, columns: std::ops::Range<u32>| {
        Some(TerminalPath {
            path: path.to_string_lossy().into_owned(),
            kind: kind.into(),
            column_start: columns.start,
            column_end: columns.end,
        })
    };
    let work = &fixture.work;

    assert_eq!(
        resolve("work", 6).await,
        path(work.join("docs/spec.md"), TerminalPathKind::File, 4..16)
    );
    assert_eq!(resolve("work", 20).await, None, "the policy excludes logs");
    assert_eq!(
        resolve("work", 44).await,
        path(
            work.join("docs/drafts"),
            TerminalPathKind::Directory,
            37..48
        )
    );
    let notes = fixture.cwd.path().join("home/notes.md");
    assert_eq!(
        resolve("work", 55).await,
        path(notes, TerminalPathKind::File, 50..60)
    );
    assert_eq!(resolve("work", 3).await, None, "a space");
    assert_eq!(
        resolve("outside", 20).await,
        path(work.join("docs/build.log"), TerminalPathKind::File, 18..32),
        "sessions outside every project offer every file"
    );
    assert_eq!(resolve("quiet", 44).await, None);
}

#[tokio::test]
async fn terminal_session_listings_keep_folders_and_the_files_quick_read_allows() {
    use mimux_wire::pb::{ListDirectoryRequest, TerminalSessionDirectory, list_directory_request};

    let fixture = terminal_path_fixture().await;
    let mut files = FileServiceClient::new(fixture.channel.clone());
    let list = |session: &str| ListDirectoryRequest {
        target: Some(list_directory_request::Target::TerminalSession(
            TerminalSessionDirectory {
                session_name: session.to_owned(),
                host: None,
                path: fixture.work.join("docs").to_string_lossy().into_owned(),
            },
        )),
        ..ListDirectoryRequest::default()
    };
    let listing = files
        .list_directory(list("work"))
        .await
        .unwrap()
        .into_inner()
        .directory
        .unwrap();
    assert_eq!(
        listing
            .entries
            .iter()
            .map(|entry| entry.name.as_str())
            .collect::<Vec<_>>(),
        ["drafts", "spec.md"]
    );
    let refused = files.list_directory(list("quiet")).await.unwrap_err();
    assert_eq!(refused.code(), tonic::Code::FailedPrecondition);
    assert_eq!(
        ErrorDetail::decode(refused.details()).unwrap().reason(),
        ErrorReason::QuickReadDisabled
    );
}

#[tokio::test]
async fn ensure_session_resolves_ownership_and_directory_and_tolerates_retries() {
    use std::os::unix::fs::PermissionsExt as _;

    use mimux_wire::pb::{EnsureTerminalSessionRequest, PauseProjectRequest};

    let cwd = tempfile::tempdir().unwrap();
    let tools = tempfile::tempdir().unwrap();
    let sessions = tools.path().join("sessions");
    std::fs::create_dir(&sessions).unwrap();
    let tmux = tools.path().join("tmux");
    std::fs::write(
        &tmux,
        r#"#!/bin/sh
state="$(dirname "$0")/sessions"
case "$1" in
  list-sessions)
    for entry in "$state"/*; do
      [ -f "$entry" ] && printf '%s:0\n' "$(basename "$entry")"
    done
    exit 0 ;;
  has-session) test -f "$state/${3#=}" ;;
  new-session)
    [ "$4" = work-4 ] && exit 2
    printf '%s' "$6" > "$state/$4"
    [ "$4" = work-3 ] && exit 2
    exit 0 ;;
  *) exit 64 ;;
esac
"#,
    )
    .unwrap();
    std::fs::set_permissions(&tmux, std::fs::Permissions::from_mode(0o755)).unwrap();
    let scope = tools.path().join("systemd-run");
    std::fs::write(
        &scope,
        "#!/bin/sh\nwhile [ \"$1\" != -- ]; do shift; done\nshift\nexec \"$@\"\n",
    )
    .unwrap();
    std::fs::set_permissions(&scope, std::fs::Permissions::from_mode(0o755)).unwrap();
    let server = support::spawn_on_free_port(|port| {
        common::spawn_server_with_mux(port, cwd.path(), "tmux", tools.path())
    });
    let channel = support::connect(server.port()).await;
    let mut projects = ProjectServiceClient::new(channel.clone());
    for (id, name) in [("WRK", "work"), ("ONE", "work-1"), ("PAU", "paused")] {
        let path = cwd.path().join(id);
        std::fs::create_dir(&path).unwrap();
        projects
            .create_project(support::create_project_request(&support::new_project(
                id, id, path, name,
            )))
            .await
            .unwrap();
    }
    projects
        .pause_project(PauseProjectRequest {
            project_id: "PAU".to_owned(),
        })
        .await
        .unwrap();
    let mut terminal = TerminalSessionServiceClient::new(channel);
    for (name, directory) in [
        ("work-1", "ONE"),
        ("work-2", "WRK"),
        // The fixture creates the session but fails its command, as a racing creator can.
        ("work-3", "WRK"),
    ] {
        for _ in 0..2 {
            terminal
                .ensure_terminal_session(EnsureTerminalSessionRequest {
                    session_name: name.to_owned(),
                    host: None,
                })
                .await
                .unwrap();
        }
        assert_eq!(
            std::fs::read_to_string(sessions.join(name)).unwrap(),
            cwd.path().join(directory).to_str().unwrap()
        );
    }
    for (name, host, code) in [
        ("work:invalid", None, tonic::Code::InvalidArgument),
        ("work-01", None, tonic::Code::NotFound),
        ("unmanaged", None, tonic::Code::NotFound),
        ("paused", None, tonic::Code::NotFound),
        ("work", Some("unknown"), tonic::Code::InvalidArgument),
        ("work-4", None, tonic::Code::Unavailable),
    ] {
        let error = terminal
            .ensure_terminal_session(EnsureTerminalSessionRequest {
                session_name: name.to_owned(),
                host: host.map(str::to_owned),
            })
            .await
            .unwrap_err();
        assert_eq!(error.code(), code, "{name}");
        assert!(!sessions.join(name).exists());
    }
}

#[tokio::test]
async fn scratch_sessions_start_in_the_home_directory_under_the_first_free_name() {
    use std::os::unix::fs::PermissionsExt as _;

    use mimux_wire::pb::StartScratchTerminalSessionRequest;

    let cwd = tempfile::tempdir().unwrap();
    let tools = tempfile::tempdir().unwrap();
    let sessions = tools.path().join("sessions");
    std::fs::create_dir(&sessions).unwrap();
    std::fs::write(sessions.join("quake"), "").unwrap();
    for (name, contents) in [
        (
            "tmux",
            r#"#!/bin/sh
state="$(dirname "$0")/sessions"
case "$1" in
  list-sessions)
    for entry in "$state"/*; do
      [ -f "$entry" ] && printf '%s:0\n' "$(basename "$entry")"
    done
    exit 0 ;;
  has-session) test -f "$state/${3#=}" ;;
  new-session)
    printf '%s' "$6" > "$state/$4"
    # Another client takes quake-3 first.
    [ "$4" = quake-3 ] && exit 2
    exit 0 ;;
  *) exit 64 ;;
esac
"#,
        ),
        (
            "systemd-run",
            "#!/bin/sh\nwhile [ \"$1\" != -- ]; do shift; done\nshift\nexec \"$@\"\n",
        ),
    ] {
        let path = tools.path().join(name);
        std::fs::write(&path, contents).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let server = support::spawn_on_free_port(|port| {
        common::spawn_server_with_mux(port, cwd.path(), "tmux", tools.path())
    });
    let channel = support::connect(server.port()).await;
    let mut projects = ProjectServiceClient::new(channel.clone());
    for (id, name) in [("WRK", "work"), ("QUA", "quake-1")] {
        let path = cwd.path().join(id);
        std::fs::create_dir(&path).unwrap();
        projects
            .create_project(support::create_project_request(&support::new_project(
                id, id, path, name,
            )))
            .await
            .unwrap();
    }
    let mut terminal = TerminalSessionServiceClient::new(channel);
    let start = |base: &str, host: Option<&str>| StartScratchTerminalSessionRequest {
        name_base: base.to_owned(),
        host: host.map(str::to_owned),
    };
    // `quake` runs and the project QUA owns `quake-1`.
    for expected in ["quake-2", "quake-4"] {
        let started = terminal
            .start_scratch_terminal_session(start("quake", None))
            .await
            .unwrap()
            .into_inner();
        assert_eq!(started.session_name, expected);
        assert_eq!(
            std::fs::read_to_string(sessions.join(expected)).unwrap(),
            cwd.path().join("home").to_str().unwrap()
        );
    }
    for (base, host, code) in [
        ("scratch", None, tonic::Code::InvalidArgument),
        ("scratch-work", None, tonic::Code::InvalidArgument),
        ("bad base", None, tonic::Code::InvalidArgument),
        ("work", None, tonic::Code::FailedPrecondition),
        ("quake", Some("unknown"), tonic::Code::InvalidArgument),
    ] {
        let error = terminal
            .start_scratch_terminal_session(start(base, host))
            .await
            .unwrap_err();
        assert_eq!(error.code(), code, "{base}");
    }
    assert!(!sessions.join("work-1").exists());
}

#[tokio::test]
async fn ensure_named_session_rejects_direct_shell_lifecycle() {
    let cwd = tempfile::tempdir().unwrap();
    let tools = tempfile::tempdir().unwrap();
    let server = support::spawn_on_free_port(|port| {
        common::spawn_server_from_settings(port, cwd.path(), tools.path())
    });
    let mut terminal = TerminalSessionServiceClient::new(support::connect(server.port()).await);
    let error = terminal
        .ensure_terminal_session(mimux_wire::pb::EnsureTerminalSessionRequest {
            session_name: "work".to_owned(),
            host: None,
        })
        .await
        .unwrap_err();
    assert_eq!(error.code(), tonic::Code::FailedPrecondition);
}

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
            "#!/bin/sh\ncase \"$*\" in\n  'list-sessions -F #{session_name}:#{session_attached}') printf 'itest:0\\n' ;;\n  'has-session -t =itest') exit 0 ;;\n  '-N -T sync set-option -w -t =itest: window-size smallest ; attach-session -t =itest') printf 'TMUX_ARGS:%s\\n' \"$*\"; exec cat ;;\n  *) printf 'unexpected tmux args: %s\\n' \"$*\" >&2; exit 64 ;;\nesac\n",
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
            "#!/bin/sh\ncase \"$*\" in\n  'list-sessions -F #{session_name}:#{session_attached}') printf 'itest:0\\n' ;;\n  'has-session -t =itest') exit 0 ;;\n  '-N -T sync set-option -w -t =itest: window-size smallest ; attach-session -t =itest') printf 'TMUX_EXITED\\n' ;;\n  *) exit 64 ;;\nesac\n",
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
            "#!/bin/sh\ncase \"$*\" in\n  'list-sessions -F #{session_name}:#{session_attached}') printf 'itest:0\\n' ;;\n  'has-session -t =itest') exit 0 ;;\n  'has-session -t =missing') exit 1 ;;\n  '-N -T sync set-option -w -t =itest: window-size smallest ; attach-session -t =itest') printf 'TMUX_EXISTING_READY\\n'; exec cat ;;\n  *) printf 'unexpected tmux args: %s\\n' \"$*\" >&2; exit 64 ;;\nesac\n",
        ).unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        dir
    }

    pub fn strict_zellij() -> tempfile::TempDir {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().unwrap();
        let script = dir.path().join("zellij");
        std::fs::write(
            &script,
            "#!/bin/sh\ncase \"$*\" in\n  'list-sessions --no-formatting') printf 'itest [Created 1s ago]\\nold [Created 2days ago] (EXITED - attach to resurrect)\\n' ;;\n  'attach itest') printf 'ZELLIJ_EXISTING_READY\\n'; exec cat ;;\n  *) printf 'unexpected zellij args: %s\\n' \"$*\" >&2; exit 64 ;;\nesac\n",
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
    SessionName::try_new(value.to_owned()).unwrap()
}

fn terminal_open_request(target: TerminalTarget) -> mimux_wire::pb::stream_open::Request {
    mimux_wire::pb::stream_open::Request::Terminal(encode_terminal_hello(&TerminalHello {
        target,
        dimensions: terminal_dimensions(),
        bandwidth_mode: mimux_wire::terminal::TerminalBandwidthMode::Standard,
        visibility: TerminalVisibility::Shown,
    }))
}

async fn open_terminal(port: u16, target: TerminalTarget) -> TestWebTransport {
    support::open_stream(port, terminal_open_request(target)).await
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
        if let TerminalServerFrame::RecentFiles(files) = frame {
            return files;
        }
    }
}

async fn assert_protocol_reset(ws: &mut TestWebTransport) {
    let error = ws.next().await.unwrap().unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::ConnectionReset, "{error}");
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

#[tokio::test]
async fn picker_target_completes_the_in_band_handshake() {
    let tmp = tempfile::tempdir().unwrap();
    let server = support::spawn_on_free_port(|port| {
        common::spawn_server(port, tmp.path(), common::stub_tmux_empty())
    });
    let mut ws = open_terminal(server.port(), TerminalTarget::Picker).await;

    assert_eq!(
        next_server_frame(&mut ws).await,
        TerminalServerFrame::Hello {
            reconnect_policy: TerminalReconnectPolicy::Explicit,
            stream_state: mimux_wire::terminal::TerminalStreamState::Fresh,
            bandwidth_mode: Some(mimux_wire::terminal::TerminalBandwidthMode::Standard),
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

#[tokio::test]
async fn visibility_changes_keep_the_open_terminal() {
    let tmp = tempfile::tempdir().unwrap();
    let server = support::spawn_on_free_port(|port| {
        common::spawn_server(port, tmp.path(), common::stub_tmux_empty())
    });
    let mut ws = connect_named_terminal(server.port(), mimux_server::ECHO_TERM).await;
    for visibility in [TerminalVisibility::Hidden, TerminalVisibility::Shown] {
        send_client_frame(&mut ws, &TerminalClientFrame::Visibility(visibility)).await;
    }
    send_terminal_input(&mut ws, b"same terminal after hiding\n".to_vec()).await;
    let output = collect_until_terminal_ready(&mut ws, "same terminal after hiding").await;
    assert!(String::from_utf8_lossy(&output).contains("same terminal after hiding"));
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
        SocketEvent::Frame(_) | SocketEvent::InvalidFrame(_) | SocketEvent::TimedOut => true,
    }
}

async fn observe_terminal_exit(ws: &mut TestWebTransport) -> TerminalExitObservation {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
    let mut observation = TerminalExitObservation::default();
    while tokio::time::Instant::now() < deadline && record_next_exit(ws, &mut observation).await {}
    observation
}

#[cfg(target_os = "linux")]
async fn flood_input(ws: &mut TestWebTransport, encoded: &[u8]) {
    for _ in 0..512 {
        if ws.send(Bytes::from(encoded.to_vec())).await.is_err() {
            return;
        }
    }
}

#[cfg(target_os = "linux")]
async fn wait_for_socket_close(ws: &mut TestWebTransport) -> bool {
    loop {
        match ws.next().await {
            Some(Err(_)) | None => return true,
            Some(Ok(_)) => {}
        }
    }
}

#[cfg(target_os = "linux")]
async fn echo_roundtrip_with_default_bound(port: u16) -> Result<(), String> {
    echo_roundtrip(port, Duration::from_secs(10)).await
}

#[cfg(target_os = "linux")]
async fn run_echo_batch(port: u16) {
    let mut tasks = tokio::task::JoinSet::new();
    for _ in 0..16 {
        tasks.spawn(echo_roundtrip_with_default_bound(port));
    }
    while let Some(result) = tasks.join_next().await {
        result.unwrap().unwrap();
    }
}

#[cfg(target_os = "linux")]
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

#[cfg(target_os = "linux")]
async fn run_concurrent_echo_round(port: u16, parent_pid: u32, baseline: &[u32], round: usize) {
    run_echo_batch(port).await;
    wait_for_child_baseline(parent_pid, baseline, round).await;
}

async fn receive_handshake(ws: &mut TestWebTransport) -> Result<TerminalServerFrame, String> {
    match ws.next().await {
        Some(Ok(encoded)) => decode_terminal_server_frame(encoded)
            .map_err(|error| format!("handshake decode failed: {error}")),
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
        SocketEvent::Frame(_) => Ok(true),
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
        .create_project(support::create_project_request(&support::new_project(
            "MISS",
            "Missing",
            data_root.join("missing-project"),
            "missing",
        )))
        .await
        .unwrap();
    let error = TerminalSessionServiceClient::new(channel)
        .check_terminal_session(CheckTerminalSessionRequest {
            host: None,
            session_name: "missing".to_owned(),
        })
        .await
        .unwrap_err();
    assert_eq!(error.code(), tonic::Code::Unavailable);

    let mut ws = open_named_terminal(port, "missing").await;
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
        .create_project(support::create_project_request(&support::new_project(
            "WORK",
            "Work",
            project_directory,
            "work",
        )))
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
    let mut ws = open_named_terminal(server.port(), "work").await;
    assert_eq!(
        next_server_frame(&mut ws).await,
        TerminalServerFrame::Hello {
            reconnect_policy: TerminalReconnectPolicy::Automatic,
            stream_state: mimux_wire::terminal::TerminalStreamState::Continued,
            bandwidth_mode: Some(mimux_wire::terminal::TerminalBandwidthMode::Standard),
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

    let mut reconnected = open_named_terminal(server.port(), "work").await;
    assert_eq!(
        next_server_frame(&mut reconnected).await,
        TerminalServerFrame::Hello {
            reconnect_policy: TerminalReconnectPolicy::Automatic,
            stream_state: mimux_wire::terminal::TerminalStreamState::Continued,
            bandwidth_mode: Some(mimux_wire::terminal::TerminalBandwidthMode::Standard),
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
    assert_eq!(available, Vec::<String>::new());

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
            host: None,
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
    for name in ["", " work-1", "work-1 ", "work.1", "work:1"] {
        let invalid = client
            .delete_terminal_session(DeleteTerminalSessionRequest {
                host: None,
                session_name: name.to_owned(),
            })
            .await
            .unwrap_err();
        assert_eq!(invalid.code(), tonic::Code::InvalidArgument);
    }
    let available = client
        .list_terminal_sessions(ListTerminalSessionsRequest {})
        .await
        .unwrap()
        .into_inner()
        .session_names;
    assert_eq!(available, ["work-1", "work-2"]);
    client
        .delete_terminal_session(DeleteTerminalSessionRequest {
            host: None,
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
            host: None,
            session_name: "work-1".to_owned(),
        })
        .await
        .unwrap_err();
    assert_eq!(missing.code(), tonic::Code::NotFound);
    assert_direct_shell_directory(&mut second, &project_directory).await;
    second.close().await.unwrap();
    let ended = tokio::time::timeout(Duration::from_secs(5), async {
        while first.next().await.is_some_and(|message| message.is_ok()) {}
    })
    .await;
    assert!(ended.is_ok(), "deleted shell attachment remained open");
}

fn deletion_tmux_fixture() -> tempfile::TempDir {
    use std::os::unix::fs::PermissionsExt;

    let tools = tempfile::tempdir().unwrap();
    let executable = tools.path().join("tmux");
    std::fs::write(
        &executable,
        r#"#!/bin/sh
state="$(dirname "$0")/deleted"
case "$*" in
  'list-sessions -F #{session_name}:#{session_attached}')
    test -f "$state" || printf 'itest:0\n'
    printf 'itest-1:0\n' ;;
  'has-session -t =itest') test ! -f "$state" ;;
  'kill-session -t =itest')
    test ! -f "$(dirname "$0")/denied" || exit 1
    test ! -f "$state" && touch "$state" ;;
  *) exit 64 ;;
esac
"#,
    )
    .unwrap();
    std::fs::set_permissions(&executable, std::fs::Permissions::from_mode(0o755)).unwrap();
    tools
}

#[tokio::test]
async fn deleting_a_tmux_session_closes_shared_tabs_and_retries_partial_failure() {
    let cwd = tempfile::tempdir().unwrap();
    let tools = deletion_tmux_fixture();
    let server = support::spawn_on_free_port(|port| {
        common::spawn_server_with_mux(port, cwd.path(), "tmux", tools.path())
    });
    let channel = support::connect(server.port()).await;
    let (profile_id, mut tabs) =
        shared_deletion_tabs(server.port(), channel.clone(), cwd.path()).await;
    let mut client = TerminalSessionServiceClient::new(channel.clone());
    let denied = tools.path().join("denied");
    std::fs::write(&denied, "").unwrap();
    let error = client
        .delete_terminal_session(DeleteTerminalSessionRequest {
            host: None,
            session_name: "itest".to_owned(),
        })
        .await
        .unwrap_err();
    assert_eq!(error.code(), tonic::Code::Unavailable);
    std::fs::remove_file(denied).unwrap();

    let database = mimux_infra::db::build_runtime_pool(&mimux_infra::db::database_path_in(
        &cwd.path().join("xdg-data"),
    ))
    .await
    .unwrap();
    sqlx::query(
        "CREATE TRIGGER reject_tab_delete BEFORE DELETE ON project_terminal_tab \
         BEGIN SELECT RAISE(ABORT, 'injected tab persistence failure'); END",
    )
    .execute(&database)
    .await
    .unwrap();
    let error = client
        .delete_terminal_session(DeleteTerminalSessionRequest {
            host: None,
            session_name: "itest".to_owned(),
        })
        .await
        .unwrap_err();
    assert_eq!(error.code(), tonic::Code::Internal);
    sqlx::query("DROP TRIGGER reject_tab_delete")
        .execute(&database)
        .await
        .unwrap();
    database.close().await;

    client
        .delete_terminal_session(DeleteTerminalSessionRequest {
            host: None,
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
    assert_eq!(available, ["itest-1"]);
    for stream in &mut tabs {
        assert_eq!(next_saved_tab_names(stream).await, ["itest-1"]);
    }
    let missing = client
        .delete_terminal_session(DeleteTerminalSessionRequest {
            host: None,
            session_name: "itest".to_owned(),
        })
        .await
        .unwrap_err();
    assert_eq!(missing.code(), tonic::Code::NotFound);

    mimux_wire::pb::profile_terminal_tab_service_client::ProfileTerminalTabServiceClient::new(
        channel,
    )
    .open_profile_terminal_tab(mimux_wire::pb::OpenProfileTerminalTabRequest {
        host: None,
        profile_id,
        session_name: "itest".to_owned(),
    })
    .await
    .unwrap();
    for stream in &mut tabs {
        assert_eq!(next_saved_tab_names(stream).await, ["itest", "itest-1"]);
    }
    client
        .delete_terminal_session(DeleteTerminalSessionRequest {
            host: None,
            session_name: "itest".to_owned(),
        })
        .await
        .unwrap();
    for stream in &mut tabs {
        assert_eq!(next_saved_tab_names(stream).await, ["itest-1"]);
    }
}

async fn shared_deletion_tabs(
    port: u16,
    channel: Channel,
    directory: &Path,
) -> (i64, Vec<TestWebTransport>) {
    use mimux_wire::pb::{self, profile_service_client::ProfileServiceClient};

    ProjectServiceClient::new(channel.clone())
        .create_project(support::create_project_request(&support::new_project(
            "TST", "Test", directory, "itest",
        )))
        .await
        .unwrap();
    let mut profiles = ProfileServiceClient::new(channel.clone());
    let mut tabs_client =
        pb::profile_terminal_tab_service_client::ProfileTerminalTabServiceClient::new(channel);
    let mut streams = Vec::new();
    let mut profile_ids = Vec::new();
    for name in ["work", "personal"] {
        let profile_id = profiles
            .create_profile(pb::CreateProfileRequest {
                profile_name: name.to_owned(),
            })
            .await
            .unwrap()
            .into_inner()
            .profile_id;
        profile_ids.push(profile_id);
        profiles
            .add_profile_projects(pb::AddProfileProjectsRequest {
                profile_id,
                project_ids: vec!["TST".to_owned()],
            })
            .await
            .unwrap();
        for session_name in ["itest", "itest-1"] {
            tabs_client
                .open_profile_terminal_tab(pb::OpenProfileTerminalTabRequest {
                    host: None,
                    profile_id,
                    session_name: session_name.to_owned(),
                })
                .await
                .unwrap();
        }
    }
    for &profile_id in &profile_ids {
        let mut stream = support::open_stream(
            port,
            pb::stream_open::Request::ProfileTabs(pb::WatchProfileTerminalTabsRequest {
                profile_id,
            }),
        )
        .await;
        assert_eq!(
            next_saved_tab_names(&mut stream).await,
            ["itest", "itest-1"]
        );
        streams.push(stream);
    }
    (profile_ids[0], streams)
}

async fn next_saved_tab_names(stream: &mut TestWebTransport) -> Vec<String> {
    let bytes = tokio::time::timeout(Duration::from_secs(3), stream.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    mimux_wire::pb::WatchProfileTerminalTabsResponse::decode(bytes)
        .unwrap()
        .tabs
        .unwrap()
        .tabs
        .into_iter()
        .map(|tab| tab.session_name)
        .collect()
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
            bandwidth_mode: Some(mimux_wire::terminal::TerminalBandwidthMode::Standard),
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
async fn zellij_named_session_bridges_the_real_server_boundary() {
    let mux = common::strict_zellij();
    let cwd = tempfile::tempdir().unwrap();
    let server = support::spawn_on_free_port(|port| {
        common::spawn_server_with_mux(port, cwd.path(), "zellij", mux.path())
    });
    let mut client = TerminalSessionServiceClient::new(support::connect(server.port()).await);
    let available = client
        .list_terminal_sessions(ListTerminalSessionsRequest {})
        .await
        .unwrap()
        .into_inner()
        .session_names;
    assert_eq!(available, ["itest"]);

    let mut ws = open_named_terminal(server.port(), "itest").await;
    assert_eq!(
        next_server_frame(&mut ws).await,
        TerminalServerFrame::Hello {
            reconnect_policy: TerminalReconnectPolicy::Automatic,
            stream_state: mimux_wire::terminal::TerminalStreamState::Fresh,
            bandwidth_mode: Some(mimux_wire::terminal::TerminalBandwidthMode::Standard),
        }
    );
    send_terminal_input(&mut ws, b"hello\n".to_vec()).await;
    let output = collect_until_terminal_ready(&mut ws, "ZELLIJ_EXISTING_READY").await;

    assert!(
        String::from_utf8_lossy(&output).contains("hello"),
        "expected zellij PTY byte round trip, got: {output:?}"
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
    let invalid = mimux_wire::pb::TerminalClientHello {
        target: Some(mimux_wire::pb::terminal_client_hello::Target::SessionName(
            "bad name".to_owned(),
        )),
        dimensions: Some(mimux_wire::pb::TerminalDimensions {
            columns: 120,
            rows: 40,
        }),
        ..Default::default()
    };
    let mut ws = support::open_stream(
        server.port(),
        mimux_wire::pb::stream_open::Request::Terminal(invalid),
    )
    .await;

    assert_protocol_reset(&mut ws).await;
}

#[tokio::test]
async fn malformed_stream_open_closes_with_a_protocol_error() {
    let tmp = tempfile::tempdir().unwrap();
    let server = support::spawn_on_free_port(|port| {
        common::spawn_server(port, tmp.path(), common::stub_tmux_empty())
    });
    let mut ws = support::stream_connection(server.port())
        .await
        .open_raw()
        .await
        .unwrap();

    ws.send(Bytes::from(vec![0x80])).await.unwrap();

    assert_protocol_reset(&mut ws).await;
}

#[tokio::test]
async fn malformed_client_frame_closes_with_a_protocol_error() {
    let tmp = tempfile::tempdir().unwrap();
    let server = support::spawn_on_free_port(|port| {
        common::spawn_server(port, tmp.path(), common::stub_tmux_empty())
    });
    let mut ws = connect_named_terminal(server.port(), mimux_server::ECHO_TERM).await;

    ws.send(Bytes::from(vec![0x80])).await.unwrap();

    assert_protocol_reset(&mut ws).await;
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
        output.contains(
            "-N -T sync set-option -w -t =itest: window-size smallest ; attach-session -t =itest"
        ) && !output.contains("new-session -A -s itest"),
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
#[expect(
    clippy::too_many_lines,
    reason = "one protocol journey verifies shared policy, live pruning and disabled-session responsiveness"
)]
async fn project_quick_read_policy_updates_live_streams_shared_by_two_profiles() {
    use mimux_models::{ProjectQuickReadMode, ViewableFileExtensions};
    use mimux_wire::pb::{
        AddProfileProjectsRequest, CreateProfileRequest, UpdateProjectRequest,
        profile_service_client::ProfileServiceClient,
    };
    let tmp = tempfile::tempdir().unwrap();
    let markdown = tmp.path().join("note.MD");
    let rust = tmp.path().join("code.rs");
    std::fs::write(&markdown, "note").unwrap();
    std::fs::write(&rust, "fn main() {}").unwrap();
    let tmux = common::stub_tmux_echo_args();
    let server = support::spawn_on_free_port(|port| {
        common::spawn_server(port, tmp.path(), tmux.to_str().unwrap())
    });
    let channel = support::connect(server.port()).await;
    let mut projects = ProjectServiceClient::new(channel.clone());
    let project = mimux_models::NewProject {
        quick_read_mode: ProjectQuickReadMode::Include,
        viewable_extensions: ViewableFileExtensions::try_new([".MD"].map(str::to_owned).to_vec())
            .unwrap(),
        ..support::new_project("MUX", "Mimux", tmp.path(), "itest")
    };
    projects
        .create_project(support::create_project_request(&project))
        .await
        .unwrap();
    let mut profiles = ProfileServiceClient::new(channel);
    for name in ["work", "personal"] {
        let profile_id = profiles
            .create_profile(CreateProfileRequest {
                profile_name: name.to_owned(),
            })
            .await
            .unwrap()
            .into_inner()
            .profile_id;
        profiles
            .add_profile_projects(AddProfileProjectsRequest {
                profile_id,
                project_ids: vec!["MUX".to_owned()],
            })
            .await
            .unwrap();
    }
    let mut first = connect_named_terminal(server.port(), "itest").await;
    let mut second = connect_named_terminal(server.port(), "itest").await;
    assert!(next_recent_files(&mut first).await.is_empty());
    assert!(next_recent_files(&mut second).await.is_empty());
    let output = format!("{} {}\n", markdown.display(), rust.display()).into_bytes();
    send_terminal_input(&mut first, output.clone()).await;
    for stream in [&mut first, &mut second] {
        assert_eq!(
            next_recent_files(stream)
                .await
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>(),
            [markdown.to_string_lossy()]
        );
    }
    for (mode, expected) in [
        (ProjectQuickReadMode::Exclude, Some(&rust)),
        (ProjectQuickReadMode::Disabled, None),
    ] {
        let changes = mimux_models::ProjectChanges {
            quick_read_mode: mimux_models::SetField::Set(mode),
            ..mimux_models::ProjectChanges::default()
        };
        projects
            .update_project(UpdateProjectRequest {
                project_id: "MUX".to_owned(),
                changes: Some((&changes).into()),
                acknowledged_warnings: Vec::new(),
            })
            .await
            .unwrap();
        assert!(next_recent_files(&mut first).await.is_empty());
        assert!(next_recent_files(&mut second).await.is_empty());
        if let Some(expected) = expected {
            send_terminal_input(&mut first, output.clone()).await;
            let expected =
                RecentFiles::try_new(vec![RecentFilePath::try_new(expected.clone()).unwrap()])
                    .unwrap();
            assert_eq!(next_recent_files(&mut first).await, expected);
            assert_eq!(next_recent_files(&mut second).await, expected);
        }
    }
    send_terminal_input(&mut first, b"typing-while-disabled\n".to_vec()).await;
    let echoed = collect_terminal_output(
        &mut first,
        Duration::from_secs(3),
        Duration::from_millis(100),
        TimeoutAction::Continue,
        |bytes| String::from_utf8_lossy(bytes).contains("typing-while-disabled"),
    )
    .await;
    assert!(String::from_utf8_lossy(&echoed).contains("typing-while-disabled"));
    let mut reconnected = connect_named_terminal(server.port(), "itest").await;
    assert!(next_recent_files(&mut reconnected).await.is_empty());
    let changes = mimux_models::ProjectChanges {
        quick_read_mode: mimux_models::SetField::Set(ProjectQuickReadMode::All),
        ..mimux_models::ProjectChanges::default()
    };
    projects
        .update_project(UpdateProjectRequest {
            project_id: "MUX".to_owned(),
            changes: Some((&changes).into()),
            acknowledged_warnings: Vec::new(),
        })
        .await
        .unwrap();
    send_terminal_input(&mut first, output).await;
    assert_eq!(next_recent_files(&mut first).await.len(), 2);
    let _ = first.close().await;
    let _ = second.close().await;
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
  '-N -T sync set-option -w -t =itest: window-size smallest ; attach-session -t =itest')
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
    assert_eq!(
        next_recent_files(&mut ws)
            .await
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>(),
        [tmp.path().join("seed.md").to_string_lossy()]
    );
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
  '-N -T sync set-option -w -t =itest: window-size smallest ; attach-session -t =itest') stty -echo; exec cat ;;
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
#[cfg(target_os = "linux")]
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

/// Verifies that a client which stops reading stalls the terminal without ending it, and that
/// closing the stalled stream still reaps the child.
#[cfg(target_os = "linux")]
#[tokio::test]
async fn echo_term_teardown_survives_nondraining_client() {
    let tmp = tempfile::tempdir().unwrap();
    let server = support::spawn_on_free_port(|port| {
        common::spawn_server(port, tmp.path(), common::stub_tmux_empty())
    });
    let server_pid = server.pid();
    // The connection outlives the stream, as a browser tab's shared session does.
    let connection = support::stream_connection(server.port()).await;
    let mut ws = connection
        .open(terminal_open_request(TerminalTarget::Named(
            mimux_models::HostSession::local(session_name(mimux_server::ECHO_TERM)),
        )))
        .await
        .unwrap();
    assert!(matches!(
        next_server_frame(&mut ws).await,
        TerminalServerFrame::Hello { .. }
    ));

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
    // Bound the flood because sender blockage is setup.
    let chunk = TerminalData::try_new(vec![b'x'; 64 * 1024]).unwrap();
    let encoded = encode_terminal_client_frame(&TerminalClientFrame::Input(chunk));
    let _ = tokio::time::timeout(Duration::from_secs(10), flood_input(&mut ws, &encoded)).await;
    assert!(proc_exists(cat_pid), "backpressure ended the terminal");

    drop(ws);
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

#[cfg(target_os = "linux")]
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

    ws.send(Bytes::from(vec![b'x'; 128 * 1024])).await.unwrap();
    let closed = tokio::time::timeout(Duration::from_secs(5), wait_for_socket_close(&mut ws))
        .await
        .unwrap_or(false);
    assert!(closed, "oversized message did not close the socket");
    wait_for_process_exit(cat_pid, Duration::from_secs(5)).await;
    echo_roundtrip(server.port(), Duration::from_secs(10))
        .await
        .unwrap();
}

#[cfg(target_os = "linux")]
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
    let mut ws = tokio::time::timeout(bound, open_named_terminal(port, mimux_server::ECHO_TERM))
        .await
        .map_err(|_| "connect timed out".to_owned())?;

    let handshake = tokio::time::timeout(bound, receive_handshake(&mut ws))
        .await
        .map_err(|_| "handshake timed out".to_string())??;
    if handshake
        != (TerminalServerFrame::Hello {
            reconnect_policy: TerminalReconnectPolicy::Explicit,
            stream_state: mimux_wire::terminal::TerminalStreamState::Fresh,
            bandwidth_mode: Some(mimux_wire::terminal::TerminalBandwidthMode::Standard),
        })
    {
        return Err(format!("unexpected handshake response: {handshake:?}"));
    }

    let input = TerminalClientFrame::Input(
        TerminalData::try_new(b"x\n".to_vec())
            .map_err(|error| format!("invalid echo input: {error}"))?,
    );
    ws.send(Bytes::from(encode_terminal_client_frame(&input)))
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
#[cfg(target_os = "linux")]
fn find_child_pid(parent_pid: u32, comm: &str) -> Option<u32> {
    find_child_pids(parent_pid, comm).into_iter().next()
}

#[cfg(target_os = "linux")]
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

#[cfg(target_os = "linux")]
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

#[cfg(target_os = "linux")]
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

#[cfg(target_os = "linux")]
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

#[cfg(target_os = "linux")]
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
            host: None,
            session_name: "itest".to_owned(),
        })
        .await
        .unwrap()
        .into_inner();
    assert!(live.live);

    let missing = client
        .check_terminal_session(CheckTerminalSessionRequest {
            host: None,
            session_name: "missing".to_owned(),
        })
        .await
        .unwrap()
        .into_inner();
    assert!(!missing.live);

    let unavailable = client
        .check_terminal_session(CheckTerminalSessionRequest {
            host: None,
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

#[tokio::test]
#[allow(clippy::panic, reason = "unexpected protocol frames fail the test")]
async fn low_bandwidth_compresses_output_and_switches_modes_on_the_existing_stream() {
    use mimux_wire::terminal::TerminalBandwidthMode;

    let tmp = tempfile::tempdir().unwrap();
    let server = support::spawn_on_free_port(|port| {
        common::spawn_server(port, tmp.path(), common::stub_tmux_empty())
    });
    let hello = TerminalHello {
        target: TerminalTarget::Named(mimux_models::HostSession::local(session_name(
            mimux_server::ECHO_TERM,
        ))),
        dimensions: terminal_dimensions(),
        bandwidth_mode: TerminalBandwidthMode::Low,
        visibility: TerminalVisibility::Shown,
    };
    let mut stream = support::open_stream(
        server.port(),
        mimux_wire::pb::stream_open::Request::Terminal(encode_terminal_hello(&hello)),
    )
    .await;
    assert!(matches!(
        next_server_frame(&mut stream).await,
        TerminalServerFrame::Hello {
            bandwidth_mode: Some(TerminalBandwidthMode::Low),
            ..
        }
    ));
    let input = b"\x1b[32mterminal traffic\x1b[0m\r\n".repeat(1024);
    send_terminal_input(&mut stream, input.clone()).await;
    let received = tokio::time::timeout(
        Duration::from_secs(5),
        collect_compressed_output(&mut stream, input.len()),
    )
    .await
    .unwrap();
    assert_eq!(received, input);

    send_client_frame(
        &mut stream,
        &TerminalClientFrame::BandwidthMode(TerminalBandwidthMode::Standard),
    )
    .await;
    send_terminal_input(&mut stream, b"mode changed\n".to_vec()).await;
    let output = tokio::time::timeout(
        Duration::from_secs(5),
        collect_standard_output_after_mode_change(&mut stream, b"mode changed\n".len()),
    )
    .await
    .unwrap();
    assert_eq!(output, b"mode changed\n");
    send_client_frame(&mut stream, &TerminalClientFrame::ResumeProbe(226)).await;
    assert_eq!(
        next_server_frame(&mut stream).await,
        TerminalServerFrame::ResumeProbeAck(226)
    );
}

#[tokio::test]
async fn an_unknown_compression_offer_gets_a_usable_standard_stream() {
    use mimux_wire::terminal::TerminalBandwidthMode;

    let tmp = tempfile::tempdir().unwrap();
    let server = support::spawn_on_free_port(|port| {
        common::spawn_server(port, tmp.path(), common::stub_tmux_empty())
    });
    let mut hello = encode_terminal_hello(&TerminalHello {
        target: TerminalTarget::Named(mimux_models::HostSession::local(session_name(
            mimux_server::ECHO_TERM,
        ))),
        dimensions: terminal_dimensions(),
        bandwidth_mode: TerminalBandwidthMode::Standard,
        visibility: TerminalVisibility::Shown,
    });
    hello.output_compression = 99;
    let mut stream = support::open_stream(
        server.port(),
        mimux_wire::pb::stream_open::Request::Terminal(hello),
    )
    .await;
    assert!(matches!(
        next_server_frame(&mut stream).await,
        TerminalServerFrame::Hello {
            bandwidth_mode: Some(TerminalBandwidthMode::Standard),
            ..
        }
    ));
    send_terminal_input(&mut stream, b"fallback\n".to_vec()).await;
    let output = collect_terminal_output(
        &mut stream,
        Duration::from_secs(5),
        Duration::from_millis(500),
        TimeoutAction::Continue,
        |output| output.len() >= 9,
    )
    .await;
    assert_eq!(output, b"fallback\n");
}

async fn collect_compressed_output(stream: &mut TestWebTransport, length: usize) -> Vec<u8> {
    use mimux_wire::terminal::{TerminalBandwidthMode, decode_terminal_server_frame_with_mode};
    let mut received = Vec::new();
    let mut compressed = false;
    while received.len() < length {
        let encoded = stream.next().await.unwrap().unwrap();
        if let Some(mimux_wire::pb::terminal_server_frame::Payload::Output(output)) =
            mimux_wire::pb::TerminalServerFrame::decode(encoded.clone())
                .unwrap()
                .payload
        {
            compressed |=
                output.compression == i32::from(mimux_wire::pb::TerminalOutputCompression::Deflate);
        }
        if let TerminalServerFrame::Output(data) =
            decode_terminal_server_frame_with_mode(encoded, TerminalBandwidthMode::Low).unwrap()
        {
            received.extend_from_slice(data.as_bytes());
        }
    }
    assert!(compressed, "server never compressed the repetitive output");
    received
}

#[allow(clippy::panic, reason = "unexpected protocol frames fail the test")]
async fn collect_standard_output_after_mode_change(
    stream: &mut TestWebTransport,
    length: usize,
) -> Vec<u8> {
    use mimux_wire::terminal::TerminalBandwidthMode;
    let mut acknowledged = false;
    let mut output = Vec::new();
    while output.len() < length {
        let encoded = stream.next().await.unwrap().unwrap();
        let frame = decode_terminal_server_frame(encoded).unwrap();
        match frame {
            TerminalServerFrame::BandwidthMode(TerminalBandwidthMode::Standard) => {
                acknowledged = true;
            }
            TerminalServerFrame::Output(data) => {
                assert!(
                    acknowledged,
                    "new-mode output arrived before its acknowledgement"
                );
                output.extend_from_slice(data.as_bytes());
            }
            other => panic!("unexpected frame after mode change: {other:?}"),
        }
    }
    output
}
