//! Runs direct shells without a multiplexer: lifecycle settings, reconnects, LAN switches,
//! quick-read, creation, and deletion.

use std::{path::Path, time::Duration};

use futures_util::{SinkExt, StreamExt};
use mimux_wire::{
    pb::{
        CheckTerminalSessionRequest, CreateProjectTerminalSessionsRequest,
        DeleteTerminalSessionRequest, GetSystemSettingsRequest, ListTerminalSessionsRequest,
        SetTerminalShellLifecycleRequest, TerminalShellLifecycle,
        project_service_client::ProjectServiceClient,
        system_settings_service_client::SystemSettingsServiceClient,
        terminal_session_service_client::TerminalSessionServiceClient,
    },
    terminal::{TerminalReconnectPolicy, TerminalRejection, TerminalServerFrame},
};

use super::{
    Channel, TestWebTransport, TimeoutAction, collect_terminal_output,
    collect_until_terminal_ready, common, connect_named_terminal, next_recent_files,
    next_server_frame, open_named_terminal, send_terminal_input, support,
};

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

async fn assert_direct_shell_reaches_port(ws: &mut TestWebTransport, port: u16) {
    send_terminal_input(ws, b"echo port-${MIMUX_PORT-unset}\n".to_vec()).await;
    let expected = format!("port-{port}");
    let output = collect_terminal_output(
        ws,
        Duration::from_secs(3),
        Duration::from_millis(300),
        TimeoutAction::Continue,
        |output| String::from_utf8_lossy(output).contains(&expected),
    )
    .await;
    assert!(
        String::from_utf8_lossy(&output).contains(&expected),
        "the direct shell does not reach the server on port {port}: {output:?}"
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
            multiplexer: None,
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
            multiplexer: None,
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
        assert_direct_shell_reaches_port(&mut ws, server.port()).await;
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
