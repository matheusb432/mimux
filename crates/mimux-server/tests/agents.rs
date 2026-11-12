#![cfg(unix)]
#![allow(clippy::unwrap_used, reason = "test setup and assertions")]

//! Drives agent reports, snapshots, answers, linked tasks, and another host's agents through a
//! real server with stubbed `tmux`, `ssh`, and `pwf`.

use std::{
    os::unix::fs::MetadataExt as _,
    path::{Path, PathBuf},
    process::Child,
    time::Duration,
};

use mimux_application::agents::{agent_thread_store::StoredAgentThread, get_agent_thread};
use mimux_models::{
    SessionName,
    agents::{
        AgentActivity, AgentAnswer, AgentContextTokens, AgentConversationId, AgentEvent,
        AgentHarness, AgentPending, AgentQuestion, AgentQuestions, AgentReport,
        AgentSessionStartSource, AgentStatus, AgentStatusLine, AgentStep, AgentSubagent,
        AgentSubagentId, AgentSubagentType, AgentTaskId, AgentTaskIds, AgentText, AgentThreadKey,
        AgentTime, AgentToolName, AgentToolUseId, AgentTurnEnding, AgentsSnapshot,
        RemoteHostAgentsObservation,
    },
    terminal_activity::TerminalPaneId,
};
use mimux_wire::{
    agents::{AgentAnswerRequest, AgentReportRequest},
    pb::{self, agent_service_client::AgentServiceClient},
};
use prost::Message as _;
use support::Channel;
use tonic::Code;

use crate::support;
mod sync;
mod thread_lifecycle;

const FIXTURE_RUNNER: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../mimux-infra/tests/fixtures/tmux"
);

/// Lists the panes in `panes` beside it and records typed keys in `keys`.
const TMUX_FIXTURE: &str = r#"
root=$(dirname "$0")
case "$*" in
  *list-panes*) cat "$root/panes" ;;
  *send-keys*) printf '%s\n' "$*" >> "$root/keys" ;;
esac
"#;

/// Streams the frames in `remote-agents` as the other host's agents, as a Mimux that predates
/// replication does, recording each watch's command in `agent-watches`, and records answers.
const SSH_FIXTURE: &str = r#"
root=$(dirname "$0")
for argument in "$@"; do remote="$argument"; done
case "$remote" in
  *"'mimux' 'agents' 'watch'"*)
    printf '%s\n' "$remote" >> "$root/agent-watches"
    if test -f "$root/agents-offline"; then cat "$root/agents-offline" >&2; exit 255; fi
    cat "$root/remote-agents"
    remaining=600
    while ! test -f "$root/agents-offline" && test "$remaining" -gt 0; do
      sleep 1
      remaining=$((remaining - 1))
    done
    cat "$root/agents-offline" >&2; exit 255 ;;
  *"'mimux' 'agents' 'answer'"*) printf '%s\n' "$remote" >> "$root/answers" ;;
  *"'list-panes'"*)
    if test -f "$root/sessions-offline"; then printf 'tmux unavailable\n' >&2; exit 1; fi
    printf '%%1\tnotes\t1\tzsh\t\n' ;;
  *) ;;
esac
"#;

const PWF_FIXTURE: &str = r#"
printf '{"id":"%s","title":"agents: report state","status":"active","body":"Goals"}' "$3"
"#;

struct AgentFixture {
    root: tempfile::TempDir,
    server: support::ServerProcess,
    channel: Channel,
}

impl AgentFixture {
    fn bin(&self) -> PathBuf {
        self.root.path().join("bin")
    }

    fn socket(&self) -> String {
        let directory = std::fs::canonicalize(self.root.path().join("tmux-tmpdir")).unwrap();
        let user = std::fs::metadata(self.root.path()).unwrap().uid();
        directory
            .join(format!("tmux-{user}"))
            .join("default")
            .to_string_lossy()
            .into_owned()
    }

    fn write_panes(&self, panes: &str) {
        let bin = self.bin();
        std::fs::write(bin.join("panes.next"), panes).unwrap();
        std::fs::rename(bin.join("panes.next"), bin.join("panes")).unwrap();
    }

    fn agents(&self) -> AgentServiceClient<Channel> {
        AgentServiceClient::new(self.channel.clone())
    }

    async fn report(&self, at: i64, event: AgentEvent) -> Result<(), tonic::Status> {
        self.report_from(&self.socket(), at, event).await
    }

    async fn report_from(
        &self,
        socket: &str,
        at: i64,
        event: AgentEvent,
    ) -> Result<(), tonic::Status> {
        self.report_as(socket, thread(), 3, at, event).await
    }

    /// Reports `event` for `thread` in pane `pane` of the tmux server at `socket`.
    async fn report_as(
        &self,
        socket: &str,
        thread: AgentThreadKey,
        pane: u32,
        at: i64,
        event: AgentEvent,
    ) -> Result<(), tonic::Status> {
        let request = AgentReportRequest {
            tmux_socket_path: socket.to_owned(),
            report: AgentReport {
                thread,
                pane: TerminalPaneId::new(pane),
                observed_at: AgentTime::from_unix_micros(at),
                tasks: AgentTaskIds::try_new(vec![
                    AgentTaskId::try_new("MUX-0290".to_owned()).unwrap(),
                ])
                .unwrap(),
                claude_home: None,
                working_directory: None,
                event,
            },
        };
        self.agents()
            .report_agent_event(pb::ReportAgentEventRequest::from(&request))
            .await
            .map(drop)
    }

    async fn answer(
        &self,
        host: Option<&str>,
        revision: u64,
        answer: AgentAnswer,
    ) -> Result<(), tonic::Status> {
        let request = AgentAnswerRequest {
            host: host.map(|host| mimux_models::RemoteHost::try_new(host.to_owned()).unwrap()),
            thread: thread(),
            revision: mimux_models::agents::AgentActivityRevision::new(revision),
            answer,
        };
        self.agents()
            .answer_agent(pb::AnswerAgentRequest::from(&request))
            .await
            .map(drop)
    }

    fn file(&self, name: &str) -> String {
        std::fs::read_to_string(self.bin().join(name)).unwrap_or_default()
    }
}

fn thread() -> AgentThreadKey {
    AgentThreadKey {
        harness: AgentHarness::ClaudeCode,
        conversation: AgentConversationId::try_new("conversation-1".to_owned()).unwrap(),
    }
}

fn install(bin: &Path, program: &str, fixture: &str) {
    std::os::unix::fs::symlink(FIXTURE_RUNNER, bin.join(program)).unwrap();
    std::fs::write(bin.join(format!("{program}.fixture")), fixture).unwrap();
}

fn spawn_server(port: u16, root: &Path) -> Child {
    support::migrate_data_home(&root.join("xdg-data"));
    support::server_command(root, &[&root.join("bin")])
        .args([
            "--port",
            &port.to_string(),
            "--interface",
            "127.0.0.1",
            "--mux",
            "tmux",
        ])
        .args(support::WEBTRANSPORT_PORT_EPHEMERAL_ARGS)
        .env("MIMUX_CONFIG", root.join("config.toml"))
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap()
}

/// A server with another host whose Mimux streams `remote_frames`, or with no other hosts.
async fn fixture(remote_frames: Option<&[u8]>) -> AgentFixture {
    fixture_with_agent_connection(remote_frames, false).await
}

async fn fixture_with_agent_connection(
    remote_frames: Option<&[u8]>,
    agents_offline: bool,
) -> AgentFixture {
    let root = tempfile::tempdir().unwrap();
    let bin = root.path().join("bin");
    std::fs::create_dir(&bin).unwrap();
    install(&bin, "tmux", TMUX_FIXTURE);
    install(&bin, "ssh", SSH_FIXTURE);
    install(&bin, "pwf", PWF_FIXTURE);
    std::fs::write(bin.join("panes"), "%3\twork\t1\tclaude\tClaude\n").unwrap();
    if agents_offline {
        std::fs::write(bin.join("agents-offline"), "Mimux unavailable\n").unwrap();
    }
    let hosts = match remote_frames {
        Some(frames) => {
            std::fs::write(bin.join("remote-agents"), frames).unwrap();
            "[\"notebook\"]"
        }
        None => "[]",
    };
    std::fs::write(
        root.path().join("config.toml"),
        format!(
            "[remote]\nname = \"{}\"\nhosts = {hosts}\n",
            support::HOST_NAME
        ),
    )
    .unwrap();
    let server = support::spawn_on_free_port(|port| spawn_server(port, root.path()));
    let channel = support::connect(server.port()).await;
    AgentFixture {
        root,
        server,
        channel,
    }
}

/// An agent stream that sends changes after its first snapshot, and the snapshot they built.
struct AgentsWatch {
    stream: support::streaming::ClientStream,
    followed: Option<AgentsSnapshot>,
}

async fn watch(fixture: &AgentFixture, local_only: bool) -> AgentsWatch {
    let stream = support::open_stream(
        fixture.server.port(),
        pb::stream_open::Request::Agents(pb::WatchAgentsRequest {
            local_only,
            changes: true,
            summary: false,
            ..pb::WatchAgentsRequest::default()
        }),
    )
    .await;
    AgentsWatch {
        stream,
        followed: None,
    }
}

/// Follows snapshots until one satisfies `accepts`.
async fn snapshot_where(
    watch: &mut AgentsWatch,
    accepts: impl Fn(&AgentsSnapshot) -> bool,
) -> AgentsSnapshot {
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let response: pb::WatchAgentsResponse = watch.stream.message().await.unwrap().unwrap();
            let snapshot =
                mimux_wire::agents::follow_agents(watch.followed.as_ref(), response).unwrap();
            watch.followed = Some(snapshot.clone());
            if accepts(&snapshot) {
                return snapshot;
            }
        }
    })
    .await
    .unwrap()
}

fn local_agent(snapshot: &AgentsSnapshot) -> Option<&AgentStatus> {
    snapshot.local.as_slice().first()
}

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

fn step(tool: &str, summary: &str) -> AgentStep {
    AgentStep {
        tool: AgentToolName::from_text(tool).unwrap(),
        summary: AgentText::from_text(summary),
    }
}

fn remote_frames(agent: &AgentStatus) -> Vec<u8> {
    let response = pb::WatchAgentsResponse {
        agents: vec![agent.into()],
        ..pb::WatchAgentsResponse::default()
    }
    .encode_to_vec();
    let mut frames = u32::try_from(response.len())
        .unwrap()
        .to_be_bytes()
        .to_vec();
    frames.extend(response);
    frames
}

#[tokio::test]
async fn reported_agents_follow_their_hooks_and_take_answers() {
    let fixture = fixture(None).await;
    let mut stream = watch(&fixture, false).await;
    fixture
        .report(
            1,
            AgentEvent::SessionStarted(AgentSessionStartSource::Other),
        )
        .await
        .unwrap();
    fixture
        .report(2, AgentEvent::PromptSubmitted)
        .await
        .unwrap();
    fixture
        .report(
            3,
            AgentEvent::PermissionRequested(step("Bash", "just test")),
        )
        .await
        .unwrap();
    let waiting = snapshot_where(&mut stream, |snapshot| {
        local_agent(snapshot).is_some_and(|agent| {
            matches!(agent.activity, AgentActivity::Waiting(_))
                && agent
                    .tasks
                    .first()
                    .is_some_and(|task| task.summary.is_some())
        })
    })
    .await;
    let agent = local_agent(&waiting).unwrap();
    assert_eq!(
        agent.session,
        SessionName::try_new("work".to_owned()).unwrap()
    );
    assert_eq!(
        agent.activity,
        AgentActivity::Waiting(AgentPending::Permission(step("Bash", "just test")))
    );
    assert_eq!(
        agent.tasks[0].summary.as_ref().unwrap().title.as_ref(),
        "agents: report state"
    );
    let revision = agent.activity_revision.get();

    let stale = fixture
        .answer(None, revision - 1, AgentAnswer::AllowOnce)
        .await;
    assert_eq!(stale.unwrap_err().code(), Code::FailedPrecondition);
    let mismatched = fixture.answer(None, revision, AgentAnswer::Retry).await;
    assert_eq!(mismatched.unwrap_err().code(), Code::FailedPrecondition);
    fixture
        .answer(None, revision, AgentAnswer::AllowOnce)
        .await
        .unwrap();
    assert!(
        fixture.file("keys").contains("send-keys -t %3 1"),
        "{}",
        fixture.file("keys")
    );
    snapshot_where(&mut stream, |snapshot| {
        local_agent(snapshot).is_some_and(|agent| agent.activity == AgentActivity::Working)
    })
    .await;

    let elsewhere = fixture
        .report_from(
            "/tmp/other/default",
            4,
            AgentEvent::TurnStopped {
                background_subagents: None,
            },
        )
        .await;
    assert_eq!(elsewhere.unwrap_err().code(), Code::FailedPrecondition);

    fixture.write_panes("%4\twork\t1\tzsh\t\n");
    snapshot_where(&mut stream, |snapshot| snapshot.local.as_slice().is_empty()).await;
    let gone = fixture.answer(None, revision, AgentAnswer::Deny).await;
    assert_eq!(gone.unwrap_err().code(), Code::NotFound);
}

#[tokio::test]
async fn reported_agents_carry_clawds_signals() {
    let fixture = fixture(None).await;
    let mut stream = watch(&fixture, false).await;
    fixture
        .report(1, AgentEvent::PromptSubmitted)
        .await
        .unwrap();
    fixture
        .report(
            2,
            AgentEvent::ToolStarted {
                step: step("Agent", "Survey"),
                tool_use: AgentToolUseId::try_new("toolu_1".to_owned()).ok(),
                subagent: None,
            },
        )
        .await
        .unwrap();
    fixture
        .report(
            3,
            AgentEvent::SubagentStarted(AgentSubagent {
                id: AgentSubagentId::try_new("a1".to_owned()).unwrap(),
                agent_type: None,
            }),
        )
        .await
        .unwrap();
    fixture
        .report(
            4,
            AgentEvent::StatusMeasured(AgentStatusLine {
                context_tokens: Some(AgentContextTokens::new(150_000)),
                session_name: AgentText::from_text("orchard"),
                ..AgentStatusLine::default()
            }),
        )
        .await
        .unwrap();
    let snapshot = snapshot_where(&mut stream, |snapshot| {
        local_agent(snapshot).is_some_and(|agent| agent.title.is_some())
    })
    .await;
    let agent = local_agent(&snapshot).unwrap();
    assert_eq!(
        agent.running_tool.as_ref().map(AsRef::as_ref),
        Some("Agent")
    );
    assert_eq!(agent.live_subagents, 1);
    assert_eq!(agent.context_tokens, Some(AgentContextTokens::new(150_000)));

    fixture
        .report(
            5,
            AgentEvent::TurnStopped {
                background_subagents: None,
            },
        )
        .await
        .unwrap();
    let snapshot = snapshot_where(&mut stream, |snapshot| {
        local_agent(snapshot).is_some_and(|agent| agent.running_tool.is_none())
    })
    .await;
    let agent = local_agent(&snapshot).unwrap();
    assert_eq!(
        agent.activity,
        AgentActivity::Done(Some(AgentTurnEnding::Answered))
    );
    assert!(agent.is_delegating());
}

#[tokio::test]
async fn a_whole_question_call_is_typed_one_key_at_a_time() {
    let fixture = fixture(None).await;
    let mut stream = watch(&fixture, false).await;
    let text = |raw: &str| AgentText::from_text(raw).unwrap();
    let question = |multi_select, options: &[&str]| {
        AgentQuestion::try_new(
            None,
            text("Which?"),
            multi_select,
            options.iter().map(|option| text(option)).collect(),
        )
        .unwrap()
    };
    fixture
        .report(1, AgentEvent::PromptSubmitted)
        .await
        .unwrap();
    fixture
        .report(
            2,
            AgentEvent::QuestionsAsked {
                questions: AgentQuestions::try_new(vec![
                    question(false, &["Loam", "Clay"]),
                    question(true, &["Beans", "Corn"]),
                ])
                .unwrap(),
                tool_use: None,
            },
        )
        .await
        .unwrap();
    let waiting = snapshot_where(&mut stream, |snapshot| {
        local_agent(snapshot).is_some_and(|agent| agent.activity.needs_owner())
    })
    .await;
    let revision = local_agent(&waiting).unwrap().activity_revision.get();
    let whole_call = |text: &str| AgentAnswer::Questions(text.parse().unwrap());

    let mismatched = fixture.answer(None, revision, whole_call("1")).await;
    assert_eq!(mismatched.unwrap_err().code(), Code::FailedPrecondition);
    fixture
        .answer(None, revision, whole_call("1;0:Peas%20early"))
        .await
        .unwrap();
    assert_eq!(
        fixture.file("keys").lines().collect::<Vec<_>>(),
        [
            "send-keys -t %3 2",
            "send-keys -t %3 1",
            "send-keys -t %3 Down",
            "send-keys -t %3 Down",
            "send-keys -t %3 -l -- Peas early",
            "send-keys -t %3 Down",
            "send-keys -t %3 Enter",
            "send-keys -t %3 1",
        ]
    );
    snapshot_where(&mut stream, |snapshot| {
        local_agent(snapshot).is_some_and(|agent| agent.activity == AgentActivity::Working)
    })
    .await;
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
    }
}

#[tokio::test]
async fn agent_and_session_capabilities_recover_independently() {
    let remote = remote_agent();
    let fixture = fixture_with_agent_connection(Some(&remote_frames(&remote)), true).await;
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
        pb::stream_open::Request::RemoteHosts(pb::WatchRemoteHostsRequest {}),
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

impl AgentFixture {
    /// The row the server stored for `key`, read once the server has stopped.
    async fn stored(&self, key: AgentThreadKey) -> StoredAgentThread {
        let pool = mimux_infra::db::build_runtime_pool(&mimux_infra::db::database_path_in(
            &self.root.path().join("xdg-data"),
        ))
        .await
        .unwrap();
        let db = mimux_infra::app_db::SqliteAppDb::new(pool);
        let stored = get_agent_thread::execute(get_agent_thread::GetAgentThread { key }, &db)
            .await
            .unwrap()
            .unwrap();
        db.shutdown().await.unwrap();
        stored
    }

    /// Stops the server with SIGTERM, as its service manager does, and starts it again with the
    /// data it kept.
    async fn restart(mut self) -> Self {
        self.server.stop();
        let root = self.root.path().to_owned();
        let server = self.server.restart(|port| spawn_server(port, &root));
        let channel = support::connect(server.port()).await;
        Self {
            root: self.root,
            server,
            channel,
        }
    }

    /// The spool `mimux agents report` appends to while the server is down: beside its database.
    fn spool(&self) -> PathBuf {
        self.root
            .path()
            .join("xdg-data/mimux")
            .join(mimux_wire::agents::report_spool::AGENT_REPORT_SPOOL_FILE_NAME)
    }

    fn spooled(&self, at: i64, event: AgentEvent) -> Vec<u8> {
        mimux_wire::agents::report_spool::encode_spooled_report(&AgentReportRequest {
            tmux_socket_path: self.socket(),
            report: AgentReport {
                thread: thread(),
                pane: TerminalPaneId::new(3),
                observed_at: AgentTime::from_unix_micros(at),
                tasks: AgentTaskIds::default(),
                claude_home: None,
                working_directory: None,
                event,
            },
        })
        .unwrap()
    }
}

fn subagent(id: &str) -> AgentSubagentId {
    AgentSubagentId::try_new(id.to_owned()).unwrap()
}

/// Reports a turn that ended answered while its subagent `helper` still runs.
async fn delegate(fixture: &AgentFixture) {
    for (at, event) in [
        (
            1,
            AgentEvent::SessionStarted(AgentSessionStartSource::Other),
        ),
        (2, AgentEvent::PromptSubmitted),
        (
            3,
            AgentEvent::SubagentStarted(AgentSubagent {
                id: subagent("helper"),
                agent_type: AgentSubagentType::from_text("general-purpose"),
            }),
        ),
        (
            4,
            AgentEvent::TurnStopped {
                background_subagents: None,
            },
        ),
    ] {
        fixture.report(at, event).await.unwrap();
    }
}

#[tokio::test]
async fn a_restart_mid_delegation_keeps_the_agents_subagents_and_revision() {
    let fixture = fixture(None).await;
    let mut stream = watch(&fixture, true).await;
    delegate(&fixture).await;
    let before = snapshot_where(&mut stream, |snapshot| {
        local_agent(snapshot).is_some_and(AgentStatus::is_delegating)
    })
    .await;
    let before = local_agent(&before).unwrap().clone();

    let fixture = fixture.restart().await;
    let mut stream = watch(&fixture, true).await;
    let after = snapshot_where(&mut stream, |snapshot| local_agent(snapshot).is_some()).await;
    let after = local_agent(&after).unwrap();
    assert!(after.is_delegating(), "{after:?}");
    assert_eq!(after.live_subagents, before.live_subagents);
    assert_eq!(
        after.live_subagent_types,
        AgentSubagentType::from_text("general-purpose")
            .into_iter()
            .collect::<Vec<_>>()
    );
    assert_eq!(after.activity_revision, before.activity_revision);
    assert_eq!(after.activity, before.activity);

    fixture
        .report(5, AgentEvent::SubagentStopped(subagent("helper")))
        .await
        .unwrap();
    let finished = snapshot_where(&mut stream, |snapshot| {
        local_agent(snapshot).is_some_and(AgentStatus::is_finished)
    })
    .await;
    assert_eq!(local_agent(&finished).unwrap().live_subagents, 0);
}

#[tokio::test]
async fn a_subagent_stop_spooled_while_the_server_was_down_applies_as_it_starts() {
    let mut fixture = fixture(None).await;
    let mut stream = watch(&fixture, true).await;
    delegate(&fixture).await;
    snapshot_where(&mut stream, |snapshot| {
        local_agent(snapshot).is_some_and(AgentStatus::is_delegating)
    })
    .await;
    drop(stream);
    fixture.server.stop();

    // An append cut short leaves a torn record behind the whole one.
    let mut spool = fixture.spooled(5, AgentEvent::SubagentStopped(subagent("helper")));
    let torn = fixture.spooled(6, AgentEvent::PromptSubmitted);
    spool.extend(&torn[..torn.len() / 2]);
    std::fs::write(fixture.spool(), spool).unwrap();
    let root = fixture.root.path().to_owned();
    fixture.server = fixture.server.restart(|port| spawn_server(port, &root));
    fixture.channel = support::connect(fixture.server.port()).await;

    let mut stream = watch(&fixture, true).await;
    let snapshot = snapshot_where(&mut stream, |snapshot| local_agent(snapshot).is_some()).await;
    let agent = local_agent(&snapshot).unwrap();
    assert!(agent.is_finished(), "{agent:?}");
    assert!(!fixture.spool().exists());
}

#[tokio::test]
async fn a_thread_that_ended_before_a_restart_resumes_with_its_revision() {
    let fixture = fixture(None).await;
    let mut stream = watch(&fixture, true).await;
    delegate(&fixture).await;
    fixture
        .report(5, AgentEvent::SubagentStopped(subagent("helper")))
        .await
        .unwrap();
    let finished = snapshot_where(&mut stream, |snapshot| {
        local_agent(snapshot).is_some_and(AgentStatus::is_finished)
    })
    .await;
    let revision = local_agent(&finished).unwrap().activity_revision;
    fixture
        .report(
            6,
            AgentEvent::SessionEnded(mimux_models::agents::AgentSessionEndReason::Other),
        )
        .await
        .unwrap();
    snapshot_where(&mut stream, |snapshot| local_agent(snapshot).is_none()).await;
    drop(stream);

    let fixture = fixture.restart().await;
    fixture
        .report(
            7,
            AgentEvent::SessionStarted(AgentSessionStartSource::Other),
        )
        .await
        .unwrap();
    let mut stream = watch(&fixture, true).await;
    let resumed = snapshot_where(&mut stream, |snapshot| local_agent(snapshot).is_some()).await;
    assert_eq!(local_agent(&resumed).unwrap().activity_revision, revision);
}

#[tokio::test]
async fn a_clear_closes_its_thread_with_this_hosts_review() {
    let mut fixture = fixture(None).await;
    let mut stream = watch(&fixture, true).await;
    for (at, event) in [
        (
            1,
            AgentEvent::SessionStarted(AgentSessionStartSource::Other),
        ),
        (2, AgentEvent::PromptSubmitted),
        (
            3,
            AgentEvent::SessionEnded(mimux_models::agents::AgentSessionEndReason::Clear),
        ),
    ] {
        fixture.report(at, event).await.unwrap();
    }
    snapshot_where(&mut stream, |snapshot| local_agent(snapshot).is_none()).await;
    drop(stream);
    fixture.server.stop();

    let stored = fixture.stored(thread()).await;
    let review = stored.review.unwrap();
    assert_eq!(review.author.as_ref(), support::HOST_NAME);
    assert_eq!(
        review.decision,
        mimux_models::agents::AgentThreadReviewDecision::Closed(stored.thread.version)
    );
    assert_eq!(review.decided_at, AgentTime::from_unix_micros(3));
}

/// A Claude Code process that runs in a pane of the fixture's tmux server, as `sleep`, until
/// dropped.
#[cfg(target_os = "linux")]
struct ClaudeProcess(Child);

#[cfg(target_os = "linux")]
impl ClaudeProcess {
    fn start(fixture: &AgentFixture) -> Self {
        Self(
            std::process::Command::new("sleep")
                .arg("60")
                .env("TMUX", format!("{},1,0", fixture.socket()))
                .env("CLAUDE_CONFIG_DIR", fixture.claude_home())
                .stdin(std::process::Stdio::null())
                .spawn()
                .unwrap(),
        )
    }
}

#[cfg(target_os = "linux")]
impl Drop for ClaudeProcess {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[cfg(target_os = "linux")]
impl AgentFixture {
    /// The default Claude home of the server's isolated home directory.
    fn claude_home(&self) -> PathBuf {
        self.root.path().join("home/.claude")
    }

    /// Writes the session file Claude Code keeps for its process `pid`.
    fn write_claude_session(&self, pid: u32, session: &str) {
        let sessions = self.claude_home().join("sessions");
        std::fs::create_dir_all(&sessions).unwrap();
        std::fs::write(sessions.join(format!("{pid}.json")), session).unwrap();
    }
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_restart_ends_threads_whose_claude_process_died_and_registers_unreported_sessions() {
    let mut fixture = fixture(None).await;
    let mut stream = watch(&fixture, true).await;
    delegate(&fixture).await;
    snapshot_where(&mut stream, |snapshot| {
        local_agent(snapshot).is_some_and(AgentStatus::is_delegating)
    })
    .await;
    drop(stream);
    fixture.server.stop();

    // The delegating thread's process died while the server was down, and another session
    // started in pane 4 without its hooks reaching the server.
    let mut exited = std::process::Command::new("true").spawn().unwrap();
    exited.wait().unwrap();
    fixture.write_claude_session(
        exited.id(),
        &format!(
            r#"{{"pid":{},"sessionId":"conversation-1","procStart":"1","tmux":"work:@1.%3","status":"idle"}}"#,
            exited.id()
        ),
    );
    let running = ClaudeProcess::start(&fixture);
    fixture.write_claude_session(
        running.0.id(),
        &format!(
            r#"{{"pid":{},"sessionId":"recovered-1","cwd":"/work/orchard","tmux":"work:@2.%4","status":"busy","statusUpdatedAt":5,"unknownField":[]}}"#,
            running.0.id()
        ),
    );
    fixture.write_panes("%3\twork\t1\tclaude\tClaude\n%4\twork\t0\tclaude\tClaude\n");
    let root = fixture.root.path().to_owned();
    fixture.server = fixture.server.restart(|port| spawn_server(port, &root));
    fixture.channel = support::connect(fixture.server.port()).await;

    let mut stream = watch(&fixture, true).await;
    let snapshot = snapshot_where(&mut stream, |snapshot| {
        snapshot.local.as_slice().len() == 1 && local_agent(snapshot).unwrap().thread != thread()
    })
    .await;
    let recovered = local_agent(&snapshot).unwrap();
    assert_eq!(recovered.thread.conversation.as_ref(), "recovered-1");
    assert_eq!(recovered.activity, AgentActivity::Working);
    assert_eq!(recovered.pane, TerminalPaneId::new(4));
    assert_eq!(recovered.session.as_ref(), "work");
    assert_eq!(
        recovered.claude_home.as_ref().map(ToString::to_string),
        fixture.claude_home().to_str().map(str::to_owned)
    );
    drop(stream);
    fixture.server.stop();

    let ended = fixture.stored(thread()).await.thread;
    assert_eq!(
        ended.ended.map(|end| end.reason),
        Some(mimux_models::agents::AgentThreadEndReason::ProcessGone)
    );
    assert_eq!(ended.subagents.live(), []);
}

#[test]
fn a_server_without_its_machines_name_refuses_to_start() {
    let root = tempfile::tempdir().unwrap();
    let config = root.path().join("config.toml");
    std::fs::write(&config, "[remote]\nhosts = []\n").unwrap();
    let unnamed = support::server_command(root.path(), &[])
        .args(["--port", "0", "--interface", "127.0.0.1"])
        .args(support::WEBTRANSPORT_PORT_EPHEMERAL_ARGS)
        .env("MIMUX_CONFIG", &config)
        .output()
        .unwrap();
    assert!(!unnamed.status.success());
    let stderr = String::from_utf8_lossy(&unnamed.stderr);
    assert!(stderr.contains("`remote.name`"), "{stderr}");
    assert!(stderr.contains(&config.display().to_string()), "{stderr}");

    let hermetic = support::server_command(root.path(), &[])
        .args(["--hermetic", "--port", "0"])
        .args(support::WEBTRANSPORT_PORT_EPHEMERAL_ARGS)
        .env_remove("MIMUX_CONFIG")
        .output()
        .unwrap();
    assert!(!hermetic.status.success());
    let stderr = String::from_utf8_lossy(&hermetic.stderr);
    assert!(
        stderr.contains("`remote.name`") && stderr.contains("MIMUX_CONFIG"),
        "{stderr}"
    );
}
