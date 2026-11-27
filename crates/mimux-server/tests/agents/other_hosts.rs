//! Another host's agents, watched through its Mimux over a stubbed `ssh`: how they arrive, take
//! answers, and recover apart from the host's sessions.

use std::time::Duration;

use mimux_models::{
    SessionName,
    agents::{
        AgentActivity, AgentAnswer, AgentStatus, AgentText, AgentTime, RemoteHostAgentsObservation,
    },
    terminal_activity::TerminalPaneId,
};
use mimux_wire::pb;
use prost::Message as _;
use tonic::Code;

use super::{
    AgentFixture, fixture, fixture_with_agent_connection, remote_frames, snapshot_where, thread,
    watch,
};
use crate::support;

async fn host_listing_where(
    stream: &mut support::streaming::ClientStream,
    accepts: impl Fn(&pb::RemoteHostSessions) -> bool,
) -> pb::RemoteHostSessions {
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let response: pb::WatchRemoteHostsResponse = stream.message().await.unwrap().unwrap();
            let host = response.remote_hosts.into_iter().next().unwrap();
            if accepts(&host) {
                return host;
            }
        }
    })
    .await
    .unwrap()
}

fn remote_agent() -> AgentStatus {
    AgentStatus {
        thread: thread(),
        session: SessionName::try_new("notes".to_owned()).unwrap(),
        pane: TerminalPaneId::new(9),
        activity: AgentActivity::Done(None),
        activity_revision: mimux_models::agents::AgentActivityRevision::new(5),
        step: None,
        turn_started_at: None,
        activity_changed_at: AgentTime::from_unix_micros(1),
        context: None,
        tasks: Vec::new(),
        running_tool: None,
        answering: false,
        live_subagents: 3,
        live_subagent_types: Vec::new(),
        prompt_cache: None,
        context_tokens: None,
        title: AgentText::from_text("Notes"),
        claude_home: None,
        silent_since: None,
        typed_answer: None,
        retrying: false,
        turn_questions: None,
    }
}

#[tokio::test]
async fn agent_and_session_capabilities_recover_independently() {
    let remote = remote_agent();
    let fixture = fixture_with_agent_connection(
        Some(&remote_frames(&remote)),
        true,
        support::RemoteHostTimerDivisor(10),
    )
    .await;
    let mut stream = watch(&fixture, false).await;
    let dormant = snapshot_where(&mut stream, |snapshot| {
        matches!(
            snapshot.remote_hosts.first().map(|host| &host.observation),
            Some(RemoteHostAgentsObservation::Unreachable(_))
        )
    })
    .await;
    assert_eq!(
        dormant.remote_hosts[0].connection,
        mimux_models::RemoteHostConnection::default()
    );

    let mut hosts = support::open_stream(
        fixture.server.port(),
        pb::stream_open::Request::RemoteHosts(pb::WatchRemoteHostsRequest {
            held_fingerprint: None,
        }),
    )
    .await;
    let running = host_listing_where(&mut hosts, |host| {
        matches!(
            host.listing,
            Some(pb::remote_host_sessions::Listing::Running(_))
        )
    })
    .await;
    assert!(running.connection.unwrap().last_seen_unix_millis.is_some());

    std::fs::write(fixture.bin().join("sessions-offline"), "").unwrap();
    pb::terminal_session_service_client::TerminalSessionServiceClient::new(fixture.channel.clone())
        .refresh_remote_hosts(pb::RefreshRemoteHostsRequest {})
        .await
        .unwrap();
    host_listing_where(&mut hosts, |host| {
        matches!(
            host.listing,
            Some(pb::remote_host_sessions::Listing::Unreachable(_))
        )
    })
    .await;

    std::fs::remove_file(fixture.bin().join("agents-offline")).unwrap();
    let snapshot = snapshot_where(&mut stream, |snapshot| {
        matches!(
            snapshot.remote_hosts.first().map(|host| &host.observation),
            Some(RemoteHostAgentsObservation::Observed(_))
        )
    })
    .await;
    assert!(snapshot.remote_hosts[0].connection.last_seen().is_some());
    assert_eq!(
        snapshot.remote_hosts[0].connection.disconnected_since(),
        None
    );
    assert_eq!(
        snapshot.remote_hosts[0].observation,
        RemoteHostAgentsObservation::Observed(
            mimux_models::agents::AgentStatuses::try_new(vec![remote]).unwrap()
        )
    );
    let sessions = pb::terminal_session_service_client::TerminalSessionServiceClient::new(
        fixture.channel.clone(),
    )
    .list_terminal_sessions(pb::ListTerminalSessionsRequest {})
    .await
    .unwrap()
    .into_inner();
    assert!(matches!(
        sessions.remote_hosts[0].listing,
        Some(pb::remote_host_sessions::Listing::Unreachable(_))
    ));

    std::fs::write(fixture.bin().join("agents-offline"), "Mimux unavailable\n").unwrap();
    let lost = snapshot_where(&mut stream, |snapshot| {
        matches!(
            snapshot.remote_hosts.first().map(|host| &host.observation),
            Some(RemoteHostAgentsObservation::Unreachable(_))
        )
    })
    .await;
    let connection = lost.remote_hosts[0].connection;
    assert!(connection.last_seen().is_some());
    assert!(connection.disconnected_since().is_some());
    std::fs::write(
        fixture.bin().join("agents-offline"),
        "Mimux still unavailable\n",
    )
    .unwrap();
    let retried = snapshot_where(&mut stream, |snapshot| {
        matches!(
            snapshot.remote_hosts.first().map(|host| &host.observation),
            Some(RemoteHostAgentsObservation::Unreachable(reason)) if reason.contains("still unavailable")
        )
    })
    .await;
    assert_eq!(retried.remote_hosts[0].connection, connection);
}

/// The watches the fixture's `ssh` ran, each by whether it asked for rows alone.
fn watches(fixture: &AgentFixture) -> Vec<bool> {
    fixture
        .file("agent-watches")
        .lines()
        .map(|command| command.contains("MIMUX_AGENTS_WATCH_ROWS_ONLY=1"))
        .collect()
}

#[tokio::test]
async fn a_host_whose_mimux_predates_replication_is_watched_only_while_a_client_follows_it() {
    let fixture = fixture(Some(&remote_frames(&remote_agent()))).await;
    let mut local_only = watch(&fixture, true).await;
    snapshot_where(&mut local_only, |_| true).await;
    tokio::time::timeout(Duration::from_secs(10), async {
        while watches(&fixture).is_empty() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(
        watches(&fixture),
        [true],
        "one watch for rows finds the host cannot sync, and no client wants its agents"
    );

    let mut stream = watch(&fixture, false).await;
    snapshot_where(&mut stream, |snapshot| {
        matches!(
            snapshot.remote_hosts.first().map(|host| &host.observation),
            Some(RemoteHostAgentsObservation::Observed(_))
        )
    })
    .await;
    assert_eq!(watches(&fixture), [true, false]);
}

#[tokio::test]
async fn other_hosts_agents_arrive_through_their_mimux_and_take_answers() {
    let fixture = fixture(Some(&remote_frames(&remote_agent()))).await;
    let mut stream = watch(&fixture, false).await;
    snapshot_where(&mut stream, |snapshot| {
        matches!(
            snapshot.remote_hosts.first().map(|host| &host.observation),
            Some(RemoteHostAgentsObservation::Observed(_))
        )
    })
    .await;
    let mut local_only = watch(&fixture, true).await;
    let snapshot = snapshot_where(&mut local_only, |_| true).await;
    assert_eq!(snapshot.remote_hosts, []);

    fixture
        .answer(Some("notebook"), 5, AgentAnswer::Option(1))
        .await
        .unwrap();
    assert!(
        fixture
            .file("answers")
            .contains("'--conversation' 'conversation-1' '--revision' '5' '--option' '1'"),
        "{}",
        fixture.file("answers")
    );
    fixture
        .answer(
            Some("notebook"),
            5,
            AgentAnswer::Questions("0;1:Peas%20early".parse().unwrap()),
        )
        .await
        .unwrap();
    assert!(
        fixture
            .file("answers")
            .contains("'--revision' '5' '--questions' '0;1:Peas%20early'"),
        "{}",
        fixture.file("answers")
    );
    let unknown = fixture
        .answer(Some("elsewhere"), 5, AgentAnswer::Retry)
        .await;
    assert_eq!(unknown.unwrap_err().code(), Code::InvalidArgument);
}

#[tokio::test]
async fn a_question_dialog_left_open_on_another_host_fails_as_it_does_here() {
    let fixture = fixture(Some(&remote_frames(&remote_agent()))).await;
    let still_open =
        mimux_application::agents::answer_agent::AnswerAgentError::DialogStillOpen.to_string();
    std::fs::write(fixture.bin().join("answer-dialog-open"), &still_open).unwrap();

    let refused = fixture
        .answer(Some("notebook"), 5, AgentAnswer::Option(1))
        .await
        .unwrap_err();
    assert_eq!(refused.code(), Code::FailedPrecondition);
    assert_eq!(refused.message(), still_open);
    assert_eq!(
        pb::ErrorDetail::decode(refused.details()).map(|detail| detail.reason()),
        Ok(pb::ErrorReason::AgentDialogOpen)
    );
}
