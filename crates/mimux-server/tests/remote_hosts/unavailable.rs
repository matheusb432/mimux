//! A configured host the server holds as not answering: attachments and session creation there
//! are refused at once, naming the host, and a relay the host does not answer marks it so.

use std::time::{Duration, Instant};

use futures_util::StreamExt as _;
use mimux_models::RemoteHostUnavailable;
use mimux_wire::{
    pb::{
        self, CreateProjectTerminalSessionsRequest, project_service_client::ProjectServiceClient,
        terminal_session_service_client::TerminalSessionServiceClient,
    },
    terminal::{TerminalRejection, TerminalServerFrame, decode_terminal_server_frame},
};
use prost::Message as _;

use super::{RemoteFixture, open_remote_terminal, remote_fixture, remote_fixture_with_connection};
use crate::support;

/// Bounds a refusal decided from the server's own listing, far below an `ssh` connect timeout.
const REFUSAL_WAIT_MAX: Duration = Duration::from_secs(3);

#[tokio::test]
async fn a_host_listed_as_unreachable_refuses_attaching_and_creating_without_connecting() {
    let fixture =
        remote_fixture_with_connection(&["alpha"], true, support::RemoteHostTimerDivisor::WHOLE)
            .await;
    wait_for_unreachable(&fixture).await;

    let started = Instant::now();
    let unavailable = rejection(&fixture, "alpha").await;
    assert!(
        started.elapsed() < REFUSAL_WAIT_MAX,
        "the refusal took {:?}",
        started.elapsed()
    );
    assert_eq!(unavailable.host().as_ref(), "notebook");
    assert_eq!(
        unavailable.reason(),
        "cannot reach notebook: host unreachable"
    );
    assert!(
        !fixture.sessions.with_extension("relay-attempts").exists(),
        "the server attempted a relay to a host it holds as unreachable"
    );

    let refused = ProjectServiceClient::new(fixture.channel.clone())
        .create_project_terminal_sessions(CreateProjectTerminalSessionsRequest {
            project_id: "ALP".to_owned(),
            session_names: vec!["alpha-1".to_owned()],
            host: Some("notebook".to_owned()),
        })
        .await
        .unwrap_err();
    assert_eq!(refused.code(), tonic::Code::Unavailable);
    assert_eq!(refused.message(), "notebook is not answering");
    let detail = pb::ErrorDetail::decode(refused.details()).unwrap();
    assert_eq!(detail.reason(), pb::ErrorReason::HostUnavailable);
    assert_eq!(detail.host_unavailable.unwrap().host, "notebook");
    assert!(
        !std::fs::read_to_string(&fixture.sessions)
            .unwrap()
            .contains("alpha-1"),
        "the refused session was created"
    );
}

#[tokio::test]
async fn a_relay_the_host_does_not_answer_is_refused_and_lists_the_host_as_unreachable() {
    let fixture = remote_fixture(&["alpha-3"]).await;
    fixture.wait_for_listing(&["alpha-3"]).await;
    std::fs::write(
        fixture.sessions.with_extension("offline"),
        "ssh: connect to host notebook port 22: Connection timed out\n",
    )
    .unwrap();

    let unavailable = rejection(&fixture, "alpha-3").await;
    assert_eq!(unavailable.host().as_ref(), "notebook");
    assert!(
        unavailable.reason().contains("Connection timed out"),
        "{unavailable:?}"
    );
    assert!(
        !unavailable.reason().contains("alpha-3"),
        "the host's reason names the attempt's session: {unavailable:?}"
    );
    assert!(
        unavailable.last_reached().is_some(),
        "the host was listed before its relay failed"
    );
    assert_eq!(
        std::fs::read_to_string(fixture.sessions.with_extension("relay-attempts")).unwrap(),
        "relay\n"
    );
    let host = remote_host(&fixture).await;
    assert!(
        matches!(
            host.listing,
            Some(pb::remote_host_sessions::Listing::Unreachable(_))
        ),
        "{host:?}"
    );
    assert_eq!(host.last_known_session_names, ["alpha-3"]);
}

/// Attaches the host's `session` and returns the host the server's rejection names.
async fn rejection(fixture: &RemoteFixture, session: &str) -> RemoteHostUnavailable {
    let mut terminal = open_remote_terminal(fixture.server.port(), session).await;
    let frame = tokio::time::timeout(Duration::from_secs(10), terminal.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    let frame = decode_terminal_server_frame(frame).unwrap();
    let unavailable = match &frame {
        TerminalServerFrame::Rejected {
            error: TerminalRejection::HostUnavailable(unavailable),
        } => Some(unavailable.clone()),
        _ => None,
    };
    assert!(
        unavailable.is_some(),
        "the server answered {frame:?} instead of naming the unavailable host"
    );
    unavailable.unwrap()
}

async fn remote_host(fixture: &RemoteFixture) -> pb::RemoteHostSessions {
    TerminalSessionServiceClient::new(fixture.channel.clone())
        .list_terminal_sessions(pb::ListTerminalSessionsRequest {})
        .await
        .unwrap()
        .into_inner()
        .remote_hosts
        .remove(0)
}

async fn wait_for_unreachable(fixture: &RemoteFixture) {
    TerminalSessionServiceClient::new(fixture.channel.clone())
        .refresh_remote_hosts(pb::RefreshRemoteHostsRequest {})
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(15), async {
        while !matches!(
            remote_host(fixture).await.listing,
            Some(pb::remote_host_sessions::Listing::Unreachable(_))
        ) {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .unwrap();
}
