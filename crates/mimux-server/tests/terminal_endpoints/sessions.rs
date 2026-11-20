//! Ensures, starts, checks, and deletes multiplexer sessions through the terminal session service.

use std::{path::Path, time::Duration};

use futures_util::StreamExt;
use mimux_wire::pb::{
    CheckTerminalSessionRequest, DeleteTerminalSessionRequest, ErrorDetail, ErrorReason,
    ListTerminalSessionsRequest, project_service_client::ProjectServiceClient,
    terminal_session_service_client::TerminalSessionServiceClient,
};
use prost::Message as _;

use super::{Channel, common, support};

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
            selection: Some(mimux_wire::pb::pause_project_request::Selection::ProjectId(
                "PAU".to_owned(),
            )),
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
async fn scratch_sessions_start_in_the_home_directory_or_the_named_one_under_the_first_free_name() {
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
        directory: None,
    };
    let start_in = |directory: &str, host: Option<&str>| StartScratchTerminalSessionRequest {
        directory: Some(directory.to_owned()),
        ..start("quake", host)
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
    let work = cwd.path().join("WRK");
    let started = terminal
        .start_scratch_terminal_session(start_in(work.to_str().unwrap(), None))
        .await
        .unwrap()
        .into_inner();
    assert_eq!(started.session_name, "quake-5");
    assert_eq!(
        std::fs::read_to_string(sessions.join("quake-5")).unwrap(),
        work.to_str().unwrap()
    );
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
    let missing = cwd.path().join("missing");
    for (request, code) in [
        (
            start_in(missing.to_str().unwrap(), None),
            tonic::Code::FailedPrecondition,
        ),
        (start_in("relative", None), tonic::Code::InvalidArgument),
        (
            start_in(work.to_str().unwrap(), Some("unknown")),
            tonic::Code::InvalidArgument,
        ),
    ] {
        let directory = request.directory.clone();
        let error = terminal
            .start_scratch_terminal_session(request)
            .await
            .unwrap_err();
        assert_eq!(error.code(), code, "{directory:?}");
    }
    assert!(!sessions.join("work-1").exists());
    assert!(!sessions.join("quake-6").exists());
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
        insert_after: None,
    })
    .await
    .unwrap();
    for stream in &mut tabs {
        assert_eq!(next_saved_tab_names(stream).await, ["itest-1", "itest"]);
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
) -> (i64, Vec<support::streaming::ClientStream>) {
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
                    insert_after: None,
                })
                .await
                .unwrap();
        }
    }
    for &profile_id in &profile_ids {
        let mut stream = support::open_stream(
            port,
            pb::stream_open::Request::ProfileTabs(pb::WatchProfileTerminalTabsRequest {
                held_fingerprint: None,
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

async fn next_saved_tab_names(stream: &mut support::streaming::ClientStream) -> Vec<String> {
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
