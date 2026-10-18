#![cfg(unix)]
#![allow(clippy::unwrap_used, reason = "unwrap can be used in test setup")]

//! Drives sessions on configured SSH hosts through a real server with a stubbed `ssh`.

use std::{os::unix::fs::PermissionsExt as _, path::Path, process::Child, time::Duration};

use futures_util::StreamExt as _;
use mimux_models::{HostSession, RemoteHost, SessionName};
use mimux_wire::{
    pb::{
        self, CheckTerminalSessionRequest, CreateProjectTerminalSessionsRequest,
        ListTerminalSessionsRequest, OpenProfileTerminalTabRequest,
        profile_service_client::ProfileServiceClient,
        profile_terminal_tab_service_client::ProfileTerminalTabServiceClient,
        project_service_client::ProjectServiceClient,
        terminal_session_service_client::TerminalSessionServiceClient,
    },
    terminal::{
        TerminalBandwidthMode, TerminalDimensions, TerminalHello, TerminalServerFrame,
        TerminalTarget, TerminalVisibility, decode_terminal_server_frame, encode_terminal_hello,
    },
};
use prost::Message as _;
use support::Channel;

mod support;

/// Lists the sessions in `sessions` beside it, records sessions created or deleted through the
/// host's Mimux there, and echoes input after reporting an attachment's remote command.
const FAKE_SSH: &str = r#"#!/bin/sh
state="$(dirname "$0")/sessions"
for argument in "$@"; do remote="$argument"; done
case "$remote" in
  *"'list-sessions'"*) cat "$state" ;;
  *"'mimux' 'project' 'sessions'"*) eval "set -- $remote"; printf '%s\n' "$5" >> "$state" ;;
  *"'mimux' 'terminal' 'delete'"*)
    eval "set -- $remote"
    grep -qx "$4" "$state" || exit 6
    grep -vx "$4" "$state" > "$state.next"; mv "$state.next" "$state" ;;
  *"'attach-session'"*) printf 'REMOTE_ATTACHED %s\n' "$remote"; exec cat ;;
  *) printf 'unexpected ssh command: %s\n' "$remote" >&2; exit 64 ;;
esac
"#;

struct RemoteFixture {
    _cwd: tempfile::TempDir,
    sessions: std::path::PathBuf,
    server: support::ServerProcess,
    channel: Channel,
    profile_id: i64,
}

fn spawn_server(port: u16, cwd: &Path, executables: &Path) -> Child {
    support::migrate_data_home(&cwd.join("xdg-data"));
    support::server_command(cwd, &[executables])
        .args([
            "--port",
            &port.to_string(),
            "--interface",
            "127.0.0.1",
            "--mux",
            "tmux",
        ])
        .args(support::WEBTRANSPORT_PORT_EPHEMERAL_ARGS)
        .env("MIMUX_CONFIG", cwd.join("config.toml"))
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap()
}

async fn remote_fixture(running: &[&str]) -> RemoteFixture {
    let cwd = tempfile::tempdir().unwrap();
    let executables = cwd.path().join("bin");
    std::fs::create_dir(&executables).unwrap();
    let ssh = executables.join("ssh");
    std::fs::write(&ssh, FAKE_SSH).unwrap();
    std::fs::set_permissions(&ssh, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::os::unix::fs::symlink("/usr/bin/true", executables.join("tmux")).unwrap();
    let sessions = executables.join("sessions");
    std::fs::write(
        &sessions,
        running.iter().fold(String::new(), |mut lines, name| {
            lines.push_str(name);
            lines.push('\n');
            lines
        }),
    )
    .unwrap();
    std::fs::write(
        cwd.path().join("config.toml"),
        "[remote]\nhosts = [\"notebook\"]\n",
    )
    .unwrap();
    let project_directory = cwd.path().join("alpha");
    std::fs::create_dir(&project_directory).unwrap();

    let server = support::spawn_on_free_port(|port| spawn_server(port, cwd.path(), &executables));
    let channel = support::connect(server.port()).await;
    ProjectServiceClient::new(channel.clone())
        .create_project(support::create_project_request(&support::new_project(
            "ALP",
            "Alpha",
            &project_directory,
            "alpha",
        )))
        .await
        .unwrap();
    let mut profiles = ProfileServiceClient::new(channel.clone());
    let profile_id = profiles
        .create_profile(pb::CreateProfileRequest {
            profile_name: "work".to_owned(),
        })
        .await
        .unwrap()
        .into_inner()
        .profile_id;
    profiles
        .add_profile_projects(pb::AddProfileProjectsRequest {
            profile_id,
            project_ids: vec!["ALP".to_owned()],
        })
        .await
        .unwrap();
    RemoteFixture {
        _cwd: cwd,
        sessions,
        server,
        channel,
        profile_id,
    }
}

impl RemoteFixture {
    async fn listed_sessions(&self) -> Option<Vec<String>> {
        let response = TerminalSessionServiceClient::new(self.channel.clone())
            .list_terminal_sessions(ListTerminalSessionsRequest {})
            .await
            .unwrap()
            .into_inner();
        assert_eq!(response.remote_hosts.len(), 1, "{response:?}");
        let host = &response.remote_hosts[0];
        assert_eq!(host.host, "notebook");
        match &host.listing {
            Some(pb::remote_host_sessions::Listing::Running(running)) => {
                Some(running.session_names.clone())
            }
            _ => None,
        }
    }

    /// Waits for a listing that names exactly `expected`.
    async fn wait_for_listing(&self, expected: &[&str]) {
        tokio::time::timeout(Duration::from_secs(15), async {
            while self.listed_sessions().await.is_none_or(|listed| {
                listed
                    .iter()
                    .map(String::as_str)
                    .ne(expected.iter().copied())
            }) {
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
        })
        .await
        .unwrap();
    }

    async fn open_tab(&self, host: Option<&str>, session: &str) -> Result<(), tonic::Status> {
        ProfileTerminalTabServiceClient::new(self.channel.clone())
            .open_profile_terminal_tab(OpenProfileTerminalTabRequest {
                profile_id: self.profile_id,
                session_name: session.to_owned(),
                host: host.map(str::to_owned),
            })
            .await
            .map(|_| ())
    }

    async fn watch_tabs(&self) -> support::streaming::ClientStream {
        support::open_stream(
            self.server.port(),
            pb::stream_open::Request::ProfileTabs(pb::WatchProfileTerminalTabsRequest {
                profile_id: self.profile_id,
            }),
        )
        .await
    }
}

async fn next_tabs(stream: &mut support::streaming::ClientStream) -> Vec<String> {
    let bytes = tokio::time::timeout(Duration::from_secs(15), stream.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    pb::WatchProfileTerminalTabsResponse::decode(bytes)
        .unwrap()
        .tabs
        .unwrap()
        .tabs
        .into_iter()
        .map(|tab| match tab.host {
            Some(host) => format!("{host}: {}", tab.session_name),
            None => tab.session_name,
        })
        .collect()
}

fn frame_output(frame: TerminalServerFrame) -> String {
    match frame {
        TerminalServerFrame::Output(data) => String::from_utf8_lossy(data.as_bytes()).into_owned(),
        _ => String::new(),
    }
}

fn remote(name: &str) -> HostSession {
    HostSession::remote(
        RemoteHost::try_new("notebook".to_owned()).unwrap(),
        SessionName::try_new(name.to_owned()).unwrap(),
    )
}

#[tokio::test]
async fn profile_tabs_hold_sessions_created_and_listed_on_configured_hosts() {
    let fixture = remote_fixture(&["alpha-3"]).await;
    fixture.wait_for_listing(&["alpha-3"]).await;

    let unknown = fixture.open_tab(Some("rig"), "alpha").await.unwrap_err();
    assert_eq!(unknown.code(), tonic::Code::InvalidArgument);
    fixture.open_tab(None, "alpha").await.unwrap();
    fixture.open_tab(Some("notebook"), "alpha-3").await.unwrap();

    ProjectServiceClient::new(fixture.channel.clone())
        .create_project_terminal_sessions(CreateProjectTerminalSessionsRequest {
            project_id: "ALP".to_owned(),
            session_names: vec!["alpha-1".to_owned()],
            host: Some("notebook".to_owned()),
        })
        .await
        .unwrap();
    assert_eq!(
        std::fs::read_to_string(&fixture.sessions).unwrap(),
        "alpha-3\nalpha-1\n"
    );
    assert_eq!(
        fixture.listed_sessions().await.unwrap(),
        ["alpha-3", "alpha-1"]
    );
    fixture.open_tab(Some("notebook"), "alpha-1").await.unwrap();
    let mut tabs = fixture.watch_tabs().await;
    assert_eq!(
        next_tabs(&mut tabs).await,
        ["alpha", "notebook: alpha-1", "notebook: alpha-3"]
    );

    let mut terminal = support::open_stream(
        fixture.server.port(),
        pb::stream_open::Request::Terminal(encode_terminal_hello(&TerminalHello {
            target: TerminalTarget::Named(remote("alpha-1")),
            dimensions: TerminalDimensions::try_new(100, 30).unwrap(),
            bandwidth_mode: TerminalBandwidthMode::Standard,
            visibility: TerminalVisibility::Hidden,
        })),
    )
    .await;
    let mut output = String::new();
    tokio::time::timeout(Duration::from_secs(10), async {
        while !output.contains("'=alpha-1'") {
            let frame = decode_terminal_server_frame(terminal.next().await.unwrap().unwrap());
            output.push_str(&frame_output(frame.unwrap()));
        }
    })
    .await
    .unwrap();
    assert!(
        output.contains(
            "REMOTE_ATTACHED 'tmux' '-N' '-T' 'sync' 'set-option' '-w' '-t' '=alpha-1:' \
             'window-size' 'smallest' ';' 'attach-session' '-t' '=alpha-1'"
        ),
        "{output}"
    );

    std::fs::write(&fixture.sessions, "alpha-1\n").unwrap();
    fixture.wait_for_listing(&["alpha-1"]).await;
    assert_eq!(next_tabs(&mut tabs).await, ["alpha", "notebook: alpha-1"]);
    let check = |session: &str| CheckTerminalSessionRequest {
        session_name: session.to_owned(),
        host: Some("notebook".to_owned()),
    };
    let mut sessions = TerminalSessionServiceClient::new(fixture.channel.clone());
    assert!(
        !sessions
            .check_terminal_session(check("alpha-3"))
            .await
            .unwrap()
            .into_inner()
            .live
    );
    assert!(
        sessions
            .check_terminal_session(check("alpha-1"))
            .await
            .unwrap()
            .into_inner()
            .live
    );

    let delete = |session: &str| pb::DeleteTerminalSessionRequest {
        session_name: session.to_owned(),
        host: Some("notebook".to_owned()),
    };
    sessions
        .delete_terminal_session(delete("alpha-1"))
        .await
        .unwrap();
    assert_eq!(std::fs::read_to_string(&fixture.sessions).unwrap(), "");
    assert_eq!(next_tabs(&mut tabs).await, ["alpha"]);
    assert_eq!(
        fixture.listed_sessions().await.unwrap(),
        Vec::<String>::new()
    );
    let missing = sessions
        .delete_terminal_session(delete("alpha-1"))
        .await
        .unwrap_err();
    assert_eq!(missing.code(), tonic::Code::NotFound);
}
