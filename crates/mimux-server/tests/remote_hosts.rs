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
        TerminalDimensions, TerminalHello, TerminalServerFrame, TerminalTarget, TerminalVisibility,
        decode_terminal_server_frame, encode_terminal_hello,
    },
};
#[cfg(target_os = "linux")]
use nix::{
    sys::signal::{Signal, kill},
    unistd::Pid,
};
use prost::Message as _;
use support::Channel;

use crate::support;

/// Lists the sessions in `sessions` beside it, each with one pane in pane scans, which it counts in
/// `sessions.scans`, records sessions
/// created or deleted through the host's Mimux there, stores uploads its Mimux receives in
/// `uploaded` beside it, and echoes input after reporting an attachment's remote command. A
/// forwarded request is kept in `forwarded-<method>` beside it and answered with
/// `reply-<method>`. Activity observers fail, so they do not count as attachments.
const FAKE_SSH: &str = r#"#!/bin/sh
state="$(dirname "$0")/sessions"
for argument in "$@"; do remote="$argument"; done
case "$remote" in
  *"'mimux' 'project' 'upload'"*)
    eval "set -- $remote"
    [ "$5 $7" = "- --json" ] || exit 64
    cat > "$(dirname "$0")/uploaded"
    printf '{\n  "path": "/srv/%s/.mimux/uploaded/%s",\n  "size_bytes": 0\n}\n' "$4" "${6#--name=}" ;;
  *"'mimux' 'forward'"*)
    eval "set -- $remote"
    cat > "$(dirname "$0")/forwarded-$3"
    cat "$(dirname "$0")/reply-$3" ;;
  *"'list-sessions'"*)
    if test -f "$state.offline"; then cat "$state.offline" >&2; exit 255; fi
    cat "$state" ;;
  *"'list-panes'"*)
    printf 'scan\n' >> "$state.scans"
    if test -f "$state.offline"; then cat "$state.offline" >&2; exit 255; fi
    listed="$state"
    pane=0
    while read -r name; do
      pane=$((pane + 1)); printf '%%%s\t%s\t1\tzsh\t\n' "$pane" "$name"
    done < "$listed" ;;
  *"'-C' 'attach-session'"*) exit 255 ;;
  *"'mimux' 'project' 'sessions'"*) eval "set -- $remote"; printf '%s\n' "$5" >> "$state" ;;
  *"'mimux' 'terminal' 'scratch'"*)
    eval "set -- $remote"
    name="$4"
    while grep -qx "$name" "$state"; do name="$name-x"; done
    printf '%s\n' "$name" >> "$state"
    printf '%s\n' "$name" ;;
  *"'mimux' 'terminal' 'delete'"*)
    eval "set -- $remote"
    grep -qx "$4" "$state" || exit 6
    grep -vx "$4" "$state" > "$state.next"; mv "$state.next" "$state" ;;
  *"'attach-session'"*)
    printf '\036mimux-ssh-ready\037'
    printf 'REMOTE_ATTACHED %s\n' "${remote#*; exec }"; exec cat ;;
  *) printf 'unexpected ssh command: %s\n' "$remote" >&2; exit 64 ;;
esac
"#;

/// Answers the fixture's next forwarded `method` request with `reply`.
fn reply_to_forwarded(
    fixture: &RemoteFixture,
    method: &str,
    reply: Result<Vec<u8>, &tonic::Status>,
) {
    let tools = fixture.sessions.parent().unwrap();
    std::fs::write(
        tools.join(format!("reply-{method}")),
        mimux_wire::host_forward::encode_host_forward_reply(reply),
    )
    .unwrap();
}

/// The last `method` request the fixture's host received.
fn forwarded<Request: prost::Message + Default>(fixture: &RemoteFixture, method: &str) -> Request {
    let tools = fixture.sessions.parent().unwrap();
    let encoded = std::fs::read(tools.join(format!("forwarded-{method}"))).unwrap();
    Request::decode(encoded.as_slice()).unwrap()
}

#[tokio::test]
async fn file_requests_for_a_host_reach_its_mimux_without_naming_it() {
    let fixture = remote_fixture(&[]).await;
    let file = pb::ReadFileResponse {
        content_type: "text/markdown".to_owned(),
        data: b"# Notes".to_vec(),
        syntax_highlight: None,
        // A host whose Mimux predates preview reads answers without the newer fields.
        ..pb::ReadFileResponse::default()
    };
    reply_to_forwarded(&fixture, "read-file", Ok(file.encode_to_vec()));
    let preview = pb::ReadFilePreviewBounds {
        text_bytes_max: 1024,
        image_edge_pixels_max: 2048,
    };
    let mut files = pb::file_service_client::FileServiceClient::new(fixture.channel.clone());
    let read = files
        .read_file(pb::ReadFileRequest {
            path: "/srv/notes.md".to_owned(),
            host: Some("notebook".to_owned()),
            preview: Some(preview),
            version_known: Some("1a.0-7".to_owned()),
        })
        .await
        .unwrap()
        .into_inner();
    assert_eq!(read, file);
    assert_eq!(
        forwarded::<pb::ReadFileRequest>(&fixture, "read-file"),
        pb::ReadFileRequest {
            path: "/srv/notes.md".to_owned(),
            host: None,
            preview: Some(preview),
            version_known: Some("1a.0-7".to_owned()),
        }
    );

    let detail = pb::ErrorDetail {
        reason: pb::ErrorReason::QuickReadDisabled.into(),
        ..pb::ErrorDetail::default()
    };
    let refusal = tonic::Status::with_details(
        tonic::Code::FailedPrecondition,
        "the session's project disables quick-read",
        detail.encode_to_vec().into(),
    );
    reply_to_forwarded(&fixture, "list-directory", Err(&refusal));
    let directory = pb::TerminalSessionDirectory {
        session_name: "alpha".to_owned(),
        host: Some("notebook".to_owned()),
        path: "/srv/alpha".to_owned(),
    };
    let target = |directory| {
        Some(pb::list_directory_request::Target::TerminalSession(
            directory,
        ))
    };
    let refused = files
        .list_directory(pb::ListDirectoryRequest {
            target: target(directory.clone()),
            ..pb::ListDirectoryRequest::default()
        })
        .await
        .unwrap_err();
    assert_eq!(refused.code(), tonic::Code::FailedPrecondition);
    assert_eq!(refused.message(), refusal.message());
    assert_eq!(refused.details(), refusal.details());
    assert_eq!(
        forwarded::<pb::ListDirectoryRequest>(&fixture, "list-directory").target,
        target(pb::TerminalSessionDirectory {
            host: None,
            ..directory
        })
    );
}

#[tokio::test]
async fn terminal_paths_on_a_host_resolve_through_its_mimux() {
    let fixture = remote_fixture(&[]).await;
    let resolved = pb::ResolveTerminalPathResponse {
        path: Some(pb::TerminalPath {
            path: "/srv/alpha/notes.md".to_owned(),
            kind: pb::TerminalPathKind::File.into(),
            column_start: 0,
            column_end: 8,
        }),
    };
    reply_to_forwarded(
        &fixture,
        "resolve-terminal-path",
        Ok(resolved.encode_to_vec()),
    );
    let mut terminal = TerminalSessionServiceClient::new(fixture.channel.clone());
    let request = pb::ResolveTerminalPathRequest {
        session_name: "alpha".to_owned(),
        host: Some("notebook".to_owned()),
        row_cells: "notes.md".chars().map(String::from).collect(),
        column: 2,
        row: 0,
    };
    assert_eq!(
        terminal
            .resolve_terminal_path(request.clone())
            .await
            .unwrap()
            .into_inner(),
        resolved
    );
    assert_eq!(
        forwarded::<pb::ResolveTerminalPathRequest>(&fixture, "resolve-terminal-path"),
        pb::ResolveTerminalPathRequest {
            host: None,
            ..request.clone()
        }
    );
    let unknown = terminal
        .resolve_terminal_path(pb::ResolveTerminalPathRequest {
            host: Some("elsewhere".to_owned()),
            ..request
        })
        .await
        .unwrap_err();
    assert_eq!(unknown.code(), tonic::Code::InvalidArgument);
}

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
    remote_fixture_with_connection(running, false).await
}

async fn remote_fixture_with_connection(running: &[&str], offline: bool) -> RemoteFixture {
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
    if offline {
        std::fs::write(sessions.with_extension("offline"), "host unreachable\n").unwrap();
    }
    std::fs::write(
        cwd.path().join("config.toml"),
        "[remote]\nname = \"test-host\"\nhosts = [\"notebook\"]\n",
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
        TerminalSessionServiceClient::new(self.channel.clone())
            .refresh_remote_hosts(pb::RefreshRemoteHostsRequest {})
            .await
            .unwrap();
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
                insert_after: None,
            })
            .await
            .map(|_| ())
    }

    /// Attaches the host's `session` and reads until the fake ssh reports the attachment.
    async fn attach(&self, session: &str) -> support::streaming::TerminalClientStream {
        let mut terminal = open_remote_terminal(self.server.port(), session).await;
        let target = format!("'={session}'");
        let mut output = String::new();
        tokio::time::timeout(Duration::from_secs(10), async {
            while !output.contains(&target) {
                let frame = decode_terminal_server_frame(terminal.next().await.unwrap().unwrap());
                output.push_str(&frame_output(frame.unwrap()));
            }
        })
        .await
        .unwrap();
        assert!(output.contains("REMOTE_ATTACHED"), "{output}");
        terminal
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

async fn remote_host_where(
    stream: &mut support::streaming::ClientStream,
    accepts: impl Fn(&pb::RemoteHostSessions) -> bool,
) -> pb::RemoteHostSessions {
    tokio::time::timeout(Duration::from_secs(40), async {
        loop {
            let response = stream
                .message::<pb::WatchRemoteHostsResponse>()
                .await
                .unwrap()
                .unwrap();
            assert_eq!(response.remote_hosts.len(), 1);
            let host = response.remote_hosts.into_iter().next().unwrap();
            assert_eq!(host.host, "notebook");
            if accepts(&host) {
                return host;
            }
        }
    })
    .await
    .unwrap()
}

fn scan_count(fixture: &RemoteFixture) -> usize {
    std::fs::read_to_string(fixture.sessions.with_extension("scans"))
        .unwrap_or_default()
        .lines()
        .count()
}

#[tokio::test]
async fn hosts_are_listed_only_while_a_client_follows_them_or_asks() {
    let fixture = remote_fixture(&["alpha"]).await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(scan_count(&fixture), 0, "nobody follows the host");

    TerminalSessionServiceClient::new(fixture.channel.clone())
        .refresh_remote_hosts(pb::RefreshRemoteHostsRequest {})
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(5), async {
        while fixture.listed_sessions().await.is_none() {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(scan_count(&fixture), 1, "a request lists the host once");

    let mut hosts = support::open_stream(
        fixture.server.port(),
        pb::stream_open::Request::RemoteHosts(pb::WatchRemoteHostsRequest {}),
    )
    .await;
    std::fs::write(&fixture.sessions, "alpha\nalpha-1\n").unwrap();
    remote_host_where(&mut hosts, |host| {
        matches!(
            &host.listing,
            Some(pb::remote_host_sessions::Listing::Running(running))
                if running.session_names == ["alpha", "alpha-1"]
        )
    })
    .await;
    assert_eq!(scan_count(&fixture), 2, "a follower lists the host at once");
}

#[tokio::test]
async fn dormant_hosts_recover_on_the_background_retry() {
    let fixture = remote_fixture_with_connection(&["alpha"], true).await;
    let mut hosts = support::open_stream(
        fixture.server.port(),
        pb::stream_open::Request::RemoteHosts(pb::WatchRemoteHostsRequest {}),
    )
    .await;
    let dormant = remote_host_where(&mut hosts, |host| {
        matches!(
            host.listing,
            Some(pb::remote_host_sessions::Listing::Unreachable(_))
        )
    })
    .await;
    assert_eq!(
        dormant.connection,
        Some(pb::RemoteHostConnection::default())
    );
    assert_eq!(dormant.last_known_session_names, Vec::<String>::new());

    let offline = fixture.sessions.with_extension("offline");
    std::fs::write(&offline, "host still unreachable\n").unwrap();
    TerminalSessionServiceClient::new(fixture.channel.clone())
        .refresh_remote_hosts(pb::RefreshRemoteHostsRequest {})
        .await
        .unwrap();
    let retried = remote_host_where(&mut hosts, |host| {
        matches!(&host.listing, Some(pb::remote_host_sessions::Listing::Unreachable(reason)) if reason.contains("still unreachable"))
    })
    .await;
    assert_eq!(retried.connection, dormant.connection);

    std::fs::remove_file(&offline).unwrap();
    let initial = remote_host_where(&mut hosts, |host| {
        matches!(
            host.listing,
            Some(pb::remote_host_sessions::Listing::Running(_))
        )
    })
    .await;
    assert_eq!(
        initial.listing,
        Some(pb::remote_host_sessions::Listing::Running(
            pb::RemoteSessionNames {
                session_names: vec!["alpha".to_owned()],
            }
        ))
    );
    let connection = initial.connection.unwrap();
    assert!(connection.last_seen_unix_millis.is_some());
    assert_eq!(connection.disconnected_since_unix_millis, None);
}

#[tokio::test]
async fn remote_host_stream_shares_listings_mutations_and_last_known_sessions() {
    let fixture = remote_fixture(&["alpha"]).await;
    fixture.wait_for_listing(&["alpha"]).await;
    let mut hosts = support::open_stream(
        fixture.server.port(),
        pb::stream_open::Request::RemoteHosts(pb::WatchRemoteHostsRequest {}),
    )
    .await;
    ProjectServiceClient::new(fixture.channel.clone())
        .create_project_terminal_sessions(CreateProjectTerminalSessionsRequest {
            project_id: "ALP".to_owned(),
            session_names: vec!["alpha-1".to_owned()],
            host: Some("notebook".to_owned()),
        })
        .await
        .unwrap();
    let created = remote_host_where(&mut hosts, |host| {
        matches!(&host.listing, Some(pb::remote_host_sessions::Listing::Running(running)) if running.session_names == ["alpha", "alpha-1"])
    })
    .await;
    assert_eq!(
        created.listing,
        Some(pb::remote_host_sessions::Listing::Running(
            pb::RemoteSessionNames {
                session_names: vec!["alpha".to_owned(), "alpha-1".to_owned()],
            }
        ))
    );
    fixture.open_tab(Some("notebook"), "alpha-1").await.unwrap();

    let offline = fixture.sessions.with_extension("offline");
    std::fs::write(&offline, "host unreachable\n").unwrap();
    TerminalSessionServiceClient::new(fixture.channel.clone())
        .refresh_remote_hosts(pb::RefreshRemoteHostsRequest {})
        .await
        .unwrap();
    let unreachable = remote_host_where(&mut hosts, |host| {
        matches!(
            host.listing,
            Some(pb::remote_host_sessions::Listing::Unreachable(_))
        )
    })
    .await;
    assert_eq!(unreachable.last_known_session_names, ["alpha", "alpha-1"]);
    let outage = unreachable.connection.as_ref().unwrap();
    assert!(outage.last_seen_unix_millis.is_some());
    assert!(outage.disconnected_since_unix_millis >= outage.last_seen_unix_millis);
    let catalog = TerminalSessionServiceClient::new(fixture.channel.clone())
        .get_terminal_catalog(pb::GetTerminalCatalogRequest {
            profile_id: fixture.profile_id,
        })
        .await
        .unwrap()
        .into_inner();
    assert_eq!(
        catalog.remote_hosts.as_slice(),
        std::slice::from_ref(&unreachable)
    );
    assert!(catalog.sessions.iter().any(|row| {
        row.session.as_ref().is_some_and(|session| {
            session.host.as_deref() == Some("notebook") && session.session_name == "alpha-1"
        }) && row.live
    }));
    let mut tabs = fixture.watch_tabs().await;
    assert_eq!(next_tabs(&mut tabs).await, ["notebook: alpha-1"]);

    std::fs::write(&offline, "host still unreachable\n").unwrap();
    TerminalSessionServiceClient::new(fixture.channel.clone())
        .refresh_remote_hosts(pb::RefreshRemoteHostsRequest {})
        .await
        .unwrap();
    let retried = remote_host_where(&mut hosts, |host| {
        matches!(&host.listing, Some(pb::remote_host_sessions::Listing::Unreachable(reason)) if reason.contains("still unreachable"))
    })
    .await;
    assert_eq!(retried.connection, unreachable.connection);

    std::fs::remove_file(offline).unwrap();
    std::fs::write(&fixture.sessions, "alpha-2\n").unwrap();
    TerminalSessionServiceClient::new(fixture.channel.clone())
        .refresh_remote_hosts(pb::RefreshRemoteHostsRequest {})
        .await
        .unwrap();
    let recovered = remote_host_where(&mut hosts, |host| {
        matches!(&host.listing, Some(pb::remote_host_sessions::Listing::Running(running)) if running.session_names == ["alpha-2"])
    })
    .await;
    assert_eq!(
        recovered.listing,
        Some(pb::remote_host_sessions::Listing::Running(
            pb::RemoteSessionNames {
                session_names: vec!["alpha-2".to_owned()],
            }
        ))
    );
    assert_eq!(recovered.last_known_session_names, Vec::<String>::new());
    let connection = recovered.connection.unwrap();
    assert!(connection.last_seen_unix_millis >= outage.last_seen_unix_millis);
    assert_eq!(connection.disconnected_since_unix_millis, None);
    let mut tabs = fixture.watch_tabs().await;
    assert_eq!(next_tabs(&mut tabs).await, ["notebook: alpha-1"]);
}

async fn open_remote_terminal(
    port: u16,
    session: &str,
) -> support::streaming::TerminalClientStream {
    support::streaming::TerminalClientStream::new(
        support::open_stream(
            port,
            pb::stream_open::Request::Terminal(encode_terminal_hello(&TerminalHello {
                target: TerminalTarget::Named(remote(session)),
                dimensions: TerminalDimensions::try_new(100, 30).unwrap(),
                visibility: TerminalVisibility::Hidden,
            })),
        )
        .await,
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
        ["alpha", "notebook: alpha-3", "notebook: alpha-1"]
    );

    let mut terminal = open_remote_terminal(fixture.server.port(), "alpha-1").await;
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
             'window-size' 'smallest' ';' 'attach-session' '-f' 'ignore-size' '-t' '=alpha-1'"
        ),
        "a hidden terminal attaches without sizing the window: {output}"
    );

    std::fs::write(&fixture.sessions, "alpha-1\n").unwrap();
    fixture.wait_for_listing(&["alpha-1"]).await;
    assert_eq!(
        next_tabs(&mut fixture.watch_tabs().await).await,
        ["alpha", "notebook: alpha-3", "notebook: alpha-1"]
    );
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
    assert_eq!(next_tabs(&mut tabs).await, ["alpha", "notebook: alpha-3"]);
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

#[tokio::test]
async fn a_session_started_after_the_hosts_last_listing_attaches() {
    let fixture = remote_fixture(&["alpha-3"]).await;
    fixture.wait_for_listing(&["alpha-3"]).await;
    std::fs::write(&fixture.sessions, "alpha-3\nalpha-4\n").unwrap();

    fixture.attach("alpha-4").await;
    assert_eq!(
        fixture.listed_sessions().await.unwrap(),
        ["alpha-3", "alpha-4"]
    );
}

/// The service stops with `KillMode=mixed`, so only the server gets SIGTERM; its attachments
/// must then read as lost, which clients retry, not as ended sessions.
#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_server_stopped_alone_drops_its_attachments_without_ending_their_sessions() {
    let fixture = remote_fixture(&["alpha-3"]).await;
    fixture.wait_for_listing(&["alpha-3"]).await;
    let mut terminal = fixture.attach("alpha-3").await;

    kill(
        Pid::from_raw(i32::try_from(fixture.server.pid()).unwrap()),
        Signal::SIGTERM,
    )
    .unwrap();
    let frames = tokio::time::timeout(Duration::from_secs(10), async {
        let mut frames = Vec::new();
        while let Some(Ok(message)) = terminal.next().await {
            frames.push(decode_terminal_server_frame(message));
        }
        frames
    })
    .await
    .unwrap();
    assert!(
        !frames
            .iter()
            .any(|frame| matches!(frame, Ok(TerminalServerFrame::Ended))),
        "{frames:?}"
    );
}

#[tokio::test]
async fn ensuring_a_remote_session_is_idempotent_and_preserves_tab_intent() {
    let fixture = remote_fixture(&["alpha-3"]).await;
    fixture.open_tab(None, "alpha").await.unwrap();
    let mut terminal = TerminalSessionServiceClient::new(fixture.channel.clone());
    let ensure = |name: &str| pb::EnsureTerminalSessionRequest {
        session_name: name.to_owned(),
        host: Some("notebook".to_owned()),
    };
    for name in ["alpha-3", "alpha-1", "alpha-1"] {
        terminal
            .ensure_terminal_session(ensure(name))
            .await
            .unwrap();
    }
    assert_eq!(
        std::fs::read_to_string(&fixture.sessions).unwrap(),
        "alpha-3\nalpha-1\n"
    );
    assert_eq!(
        fixture.listed_sessions().await.unwrap(),
        ["alpha-3", "alpha-1"]
    );
    let mut tabs = fixture.watch_tabs().await;
    assert_eq!(next_tabs(&mut tabs).await, ["alpha"]);

    let unknown = terminal
        .ensure_terminal_session(ensure("unmanaged"))
        .await
        .unwrap_err();
    assert_eq!(unknown.code(), tonic::Code::NotFound);
    let unknown_host = terminal
        .ensure_terminal_session(pb::EnsureTerminalSessionRequest {
            session_name: "alpha".to_owned(),
            host: Some("unknown".to_owned()),
        })
        .await
        .unwrap_err();
    assert_eq!(unknown_host.code(), tonic::Code::InvalidArgument);

    let ssh = fixture.sessions.with_file_name("ssh");
    std::fs::write(
        &ssh,
        FAKE_SSH.replace(r#">> "$state" ;;"#, r#">> "$state"; exit 1 ;;"#),
    )
    .unwrap();
    terminal
        .ensure_terminal_session(ensure("alpha-2"))
        .await
        .unwrap();
    assert_eq!(
        std::fs::read_to_string(&fixture.sessions).unwrap(),
        "alpha-3\nalpha-1\nalpha-2\n"
    );

    std::fs::write(&ssh, "#!/bin/sh\nexit 255\n").unwrap();
    let unavailable = terminal
        .ensure_terminal_session(ensure("alpha-4"))
        .await
        .unwrap_err();
    assert_eq!(unavailable.code(), tonic::Code::Unavailable);
    assert!(
        !std::fs::read_to_string(&fixture.sessions)
            .unwrap()
            .contains("alpha-4")
    );
}

#[tokio::test]
async fn scratch_sessions_start_through_the_hosts_mimux_and_publish_its_listing() {
    let fixture = remote_fixture(&["quake"]).await;
    fixture.wait_for_listing(&["quake"]).await;
    let started = TerminalSessionServiceClient::new(fixture.channel.clone())
        .start_scratch_terminal_session(pb::StartScratchTerminalSessionRequest {
            name_base: "quake".to_owned(),
            host: Some("notebook".to_owned()),
        })
        .await
        .unwrap()
        .into_inner();
    assert_eq!(started.session_name, "quake-x");
    assert_eq!(
        fixture.listed_sessions().await.unwrap(),
        ["quake", "quake-x"]
    );

    std::fs::write(
        fixture.sessions.with_file_name("ssh"),
        "#!/bin/sh\nexit 255\n",
    )
    .unwrap();
    let unavailable = TerminalSessionServiceClient::new(fixture.channel.clone())
        .start_scratch_terminal_session(pb::StartScratchTerminalSessionRequest {
            name_base: "quake".to_owned(),
            host: Some("notebook".to_owned()),
        })
        .await
        .unwrap_err();
    assert_eq!(unavailable.code(), tonic::Code::Unavailable);
}

#[tokio::test]
async fn project_uploads_reach_a_configured_hosts_mimux_and_return_its_path() {
    use mimux_wire::pb::{UploadProjectFileRequest, file_service_client::FileServiceClient};

    let fixture = remote_fixture(&[]).await;
    let mut files = FileServiceClient::new(fixture.channel.clone());
    let upload = |host: &str| UploadProjectFileRequest {
        project_id: "ALP".to_owned(),
        directory_path: None,
        file_name: "diagram.png".to_owned(),
        data: b"invented image bytes".to_vec(),
        host: Some(host.to_owned()),
    };
    let uploaded = files
        .upload_project_file(upload("notebook"))
        .await
        .unwrap()
        .into_inner();
    assert_eq!(uploaded.path, "/srv/ALP/.mimux/uploaded/diagram.png");
    let ssh = fixture.sessions.with_file_name("ssh");
    assert_eq!(
        std::fs::read(ssh.with_file_name("uploaded")).unwrap(),
        b"invented image bytes"
    );

    let unknown = files.upload_project_file(upload("rig")).await.unwrap_err();
    assert_eq!(unknown.code(), tonic::Code::InvalidArgument);
    let confirmed = files
        .upload_project_file(UploadProjectFileRequest {
            directory_path: Some("/srv/ALP/.mimux/uploaded".to_owned()),
            ..upload("notebook")
        })
        .await
        .unwrap_err();
    assert_eq!(confirmed.code(), tonic::Code::InvalidArgument);

    for (body, code, message) in [
        (
            "printf 'error: unrecognized subcommand %s\\n' \"'upload'\" >&2\nexit 2",
            tonic::Code::FailedPrecondition,
            "the Mimux on notebook predates uploads from standard input; update it there: \
             error: unrecognized subcommand 'upload'",
        ),
        (
            "echo 'mimux: project is paused' >&2\nexit 4",
            tonic::Code::FailedPrecondition,
            "the Mimux on notebook refused the upload: project is paused",
        ),
        (
            "echo 'mimux: project was not found' >&2\nexit 6",
            tonic::Code::NotFound,
            "the Mimux on notebook refused the upload: project was not found",
        ),
        (
            "echo 'Connection refused' >&2\nexit 255",
            tonic::Code::Unavailable,
            "cannot reach notebook: Connection refused",
        ),
    ] {
        std::fs::write(&ssh, format!("#!/bin/sh\n{body}\n")).unwrap();
        let error = files
            .upload_project_file(upload("notebook"))
            .await
            .unwrap_err();
        assert_eq!((error.code(), error.message()), (code, message), "{body}");
    }
}

#[tokio::test]
async fn remote_session_mutations_wait_for_in_flight_listings() {
    #[derive(Clone, Copy, Debug)]
    enum Mutation {
        Ensure,
        Create,
        Delete,
    }

    let fixture = remote_fixture(&["alpha"]).await;
    fixture.wait_for_listing(&["alpha"]).await;
    fixture.open_tab(None, "alpha").await.unwrap();
    let delayed = FAKE_SSH.replace(
        r#"    listed="$state"
"#,
        r#"    listed="$state"
    if mv "$state.listing-armed" "$state.listing-claimed" 2>/dev/null; then
      cp "$state" "$state.listing-snapshot"
      listed="$state.listing-snapshot"
      : > "$state.listing-started"
      attempts=0
      while ! test -f "$state.listing-release"; do
        attempts=$((attempts + 1))
        [ "$attempts" -lt 200 ] || exit 1
        sleep 0.05
      done
    fi
"#,
    );
    assert_ne!(delayed, FAKE_SSH);
    std::fs::write(fixture.sessions.with_file_name("ssh"), delayed).unwrap();

    for (operation, expected) in [
        (Mutation::Ensure, vec!["alpha", "alpha-1"]),
        (Mutation::Create, vec!["alpha", "alpha-1", "alpha-2"]),
        (Mutation::Delete, vec!["alpha", "alpha-2"]),
    ] {
        let release = hold_next_listing(&fixture).await;
        let mutation = async {
            let mut terminal = TerminalSessionServiceClient::new(fixture.channel.clone());
            match operation {
                Mutation::Ensure => terminal
                    .ensure_terminal_session(pb::EnsureTerminalSessionRequest {
                        session_name: "alpha-1".to_owned(),
                        host: Some("notebook".to_owned()),
                    })
                    .await
                    .map(|_| ()),
                Mutation::Create => ProjectServiceClient::new(fixture.channel.clone())
                    .create_project_terminal_sessions(CreateProjectTerminalSessionsRequest {
                        project_id: "ALP".to_owned(),
                        session_names: vec!["alpha-2".to_owned()],
                        host: Some("notebook".to_owned()),
                    })
                    .await
                    .map(|_| ()),
                Mutation::Delete => terminal
                    .delete_terminal_session(pb::DeleteTerminalSessionRequest {
                        session_name: "alpha-1".to_owned(),
                        host: Some("notebook".to_owned()),
                    })
                    .await
                    .map(|_| ()),
            }
        };
        tokio::pin!(mutation);
        let completed = tokio::time::timeout(Duration::from_millis(250), &mut mutation).await;
        std::fs::write(release, "").unwrap();
        assert!(
            completed.is_err(),
            "{operation:?} overtook an older listing"
        );
        tokio::time::timeout(Duration::from_secs(10), &mut mutation)
            .await
            .unwrap()
            .unwrap();
        match operation {
            Mutation::Ensure => fixture.open_tab(Some("notebook"), "alpha-1").await.unwrap(),
            Mutation::Create => fixture.open_tab(Some("notebook"), "alpha-2").await.unwrap(),
            Mutation::Delete => {}
        }
        assert_eq!(fixture.listed_sessions().await.unwrap(), expected);
        let mut tabs = fixture.watch_tabs().await;
        assert_eq!(
            next_tabs(&mut tabs).await,
            std::iter::once("alpha".to_owned())
                .chain(
                    expected
                        .iter()
                        .skip(1)
                        .map(|name| format!("notebook: {name}"))
                )
                .collect::<Vec<_>>()
        );
    }
}

async fn hold_next_listing(fixture: &RemoteFixture) -> std::path::PathBuf {
    let started = fixture.sessions.with_extension("listing-started");
    let release = fixture.sessions.with_extension("listing-release");
    for path in [&started, &release] {
        if path.exists() {
            std::fs::remove_file(path).unwrap();
        }
    }
    std::fs::write(fixture.sessions.with_extension("listing-armed"), "").unwrap();
    TerminalSessionServiceClient::new(fixture.channel.clone())
        .refresh_remote_hosts(pb::RefreshRemoteHostsRequest {})
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(10), async {
        while !started.exists() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    release
}
