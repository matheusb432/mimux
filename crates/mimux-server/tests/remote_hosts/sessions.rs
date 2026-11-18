//! Sessions on a configured host: profile tabs, attaching, ensuring, scratch sessions, and a server
//! stopped alone.

use std::time::Duration;

use futures_util::StreamExt as _;
#[cfg(target_os = "linux")]
use mimux_wire::terminal::TerminalServerFrame;
use mimux_wire::{
    pb::{
        self, CheckTerminalSessionRequest, CreateProjectTerminalSessionsRequest,
        project_service_client::ProjectServiceClient,
        terminal_session_service_client::TerminalSessionServiceClient,
    },
    terminal::{TerminalDimensions, TerminalVisibility, decode_terminal_server_frame},
};
#[cfg(target_os = "linux")]
use nix::{
    sys::signal::{Signal, kill},
    unistd::Pid,
};

use super::{FAKE_SSH, next_tabs, remote_fixture};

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

    fixture.attach("alpha-1").await;
    let hello = fixture.relay_hellos().remove(0);
    assert_eq!(
        (hello.visibility, hello.dimensions),
        (
            TerminalVisibility::Hidden,
            TerminalDimensions::try_new(100, 30).unwrap()
        ),
        "the host's Mimux attaches as this terminal asked"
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
    let start = |directory: Option<&str>| pb::StartScratchTerminalSessionRequest {
        name_base: "quake".to_owned(),
        host: Some("notebook".to_owned()),
        directory: directory.map(str::to_owned),
    };
    let mut terminal = TerminalSessionServiceClient::new(fixture.channel.clone());
    let started = terminal
        .start_scratch_terminal_session(start(None))
        .await
        .unwrap()
        .into_inner();
    assert_eq!(started.session_name, "quake-x");
    assert_eq!(
        fixture.listed_sessions().await.unwrap(),
        ["quake", "quake-x"]
    );
    let started = terminal
        .start_scratch_terminal_session(start(Some("/srv/notebook work")))
        .await
        .unwrap()
        .into_inner();
    assert_eq!(started.session_name, "quake-x-x");
    let directories = fixture.sessions.with_extension("scratch-directories");
    assert_eq!(
        std::fs::read_to_string(&directories).unwrap(),
        "/srv/notebook work\n"
    );
    let relative = terminal
        .start_scratch_terminal_session(start(Some("work")))
        .await
        .unwrap_err();
    assert_eq!(relative.code(), tonic::Code::InvalidArgument);

    std::fs::write(
        fixture.sessions.with_file_name("ssh"),
        "#!/bin/sh\necho \"error: unexpected argument '--dir' found\" >&2\nexit 2\n",
    )
    .unwrap();
    let predates = terminal
        .start_scratch_terminal_session(start(Some("/srv/notebook work")))
        .await
        .unwrap_err();
    assert_eq!(predates.code(), tonic::Code::FailedPrecondition);
    assert_eq!(
        <pb::ErrorDetail as prost::Message>::decode(predates.details())
            .unwrap()
            .reason(),
        pb::ErrorReason::HostMimuxUnsupported
    );
    assert!(
        predates
            .message()
            .contains("the Mimux on notebook predates starting sessions in a directory"),
        "{predates:?}"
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
            directory: None,
        })
        .await
        .unwrap_err();
    assert_eq!(unavailable.code(), tonic::Code::Unavailable);
}
