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

use mimux_models::{
    SessionName,
    agents::{
        AgentActivity, AgentAnswer, AgentContextTokens, AgentConversationId, AgentEvent,
        AgentPending, AgentQuestion, AgentQuestions, AgentReport, AgentStatus, AgentStatusLine,
        AgentStep, AgentSubagentId, AgentTaskId, AgentTaskIds, AgentText, AgentTime, AgentToolName,
        AgentToolUseId, AgentTurnEnding, AgentsSnapshot, RemoteHostAgentsObservation,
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

mod support;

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

/// Streams the frames in `remote-agents` as the other host's agents and records answers.
const SSH_FIXTURE: &str = r#"
root=$(dirname "$0")
for argument in "$@"; do remote="$argument"; done
case "$remote" in
  *"'mimux' 'agents' 'watch'"*) cat "$root/remote-agents"; exec sleep 600 ;;
  *"'mimux' 'agents' 'answer'"*) printf '%s\n' "$remote" >> "$root/answers" ;;
  *"'list-sessions'"*) printf 'notes\n' ;;
  *) ;;
esac
"#;

const PWF_FIXTURE: &str = r#"
case "$4" in
  --long=json) printf '{"id":"%s","title":"agents: report state","status":"active","body":"Goals"}' "$3" ;;
  --path) printf '/tasks/%s.md\n' "$3" ;;
esac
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
        let request = AgentReportRequest {
            tmux_socket_path: socket.to_owned(),
            report: AgentReport {
                conversation: conversation(),
                pane: TerminalPaneId::new(3),
                observed_at: AgentTime::from_unix_micros(at),
                tasks: AgentTaskIds::try_new(vec![
                    AgentTaskId::try_new("MUX-0290".to_owned()).unwrap(),
                ])
                .unwrap(),
                harness: mimux_models::agents::AgentHarness::ClaudeCode,
                claude_home: None,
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
            conversation: conversation(),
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

fn conversation() -> AgentConversationId {
    AgentConversationId::try_new("conversation-1".to_owned()).unwrap()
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
    let root = tempfile::tempdir().unwrap();
    let bin = root.path().join("bin");
    std::fs::create_dir(&bin).unwrap();
    install(&bin, "tmux", TMUX_FIXTURE);
    install(&bin, "ssh", SSH_FIXTURE);
    install(&bin, "pwf", PWF_FIXTURE);
    std::fs::write(bin.join("panes"), "%3\twork\t1\tclaude\tClaude\n").unwrap();
    let hosts = match remote_frames {
        Some(frames) => {
            std::fs::write(bin.join("remote-agents"), frames).unwrap();
            "[\"notebook\"]"
        }
        None => "[]",
    };
    std::fs::write(
        root.path().join("config.toml"),
        format!("[remote]\nhosts = {hosts}\n"),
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

async fn watch(fixture: &AgentFixture, local_only: bool) -> support::streaming::ClientStream {
    support::open_stream(
        fixture.server.port(),
        pb::stream_open::Request::Agents(pb::WatchAgentsRequest { local_only }),
    )
    .await
}

/// Reads snapshots until one satisfies `accepts`.
async fn snapshot_where(
    stream: &mut support::streaming::ClientStream,
    accepts: impl Fn(&AgentsSnapshot) -> bool,
) -> AgentsSnapshot {
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let response: pb::WatchAgentsResponse = stream.message().await.unwrap().unwrap();
            let snapshot = AgentsSnapshot::try_from(response).unwrap();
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

fn step(tool: &str, summary: &str) -> AgentStep {
    AgentStep {
        tool: AgentToolName::from_text(tool).unwrap(),
        summary: AgentText::from_text(summary),
    }
}

fn remote_frames(agent: &AgentStatus) -> Vec<u8> {
    let response = pb::WatchAgentsResponse {
        agents: vec![agent.into()],
        remote_hosts: Vec::new(),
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
    fixture.report(1, AgentEvent::SessionStarted).await.unwrap();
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

    let task = fixture
        .agents()
        .get_agent_task(pb::GetAgentTaskRequest {
            task_id: "MUX-0290".to_owned(),
        })
        .await
        .unwrap()
        .into_inner();
    assert_eq!(
        (task.body.as_str(), task.path.as_str()),
        ("Goals", "/tasks/MUX-0290.md")
    );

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
                by_subagent: false,
            },
        )
        .await
        .unwrap();
    fixture
        .report(
            3,
            AgentEvent::SubagentStarted(AgentSubagentId::try_new("a1".to_owned()).unwrap()),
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

#[tokio::test]
async fn other_hosts_agents_arrive_through_their_mimux_and_take_answers() {
    let remote = AgentStatus {
        conversation: conversation(),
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
        prompt_cache: None,
        context_tokens: None,
        title: AgentText::from_text("Notes"),
        harness: mimux_models::agents::AgentHarness::ClaudeCode,
        claude_home: None,
    };
    let fixture = fixture(Some(&remote_frames(&remote))).await;
    let mut stream = watch(&fixture, false).await;
    let snapshot = snapshot_where(&mut stream, |snapshot| {
        matches!(
            snapshot.remote_hosts.first().map(|host| &host.observation),
            Some(RemoteHostAgentsObservation::Observed(_))
        )
    })
    .await;
    assert_eq!(
        snapshot.remote_hosts[0].observation,
        RemoteHostAgentsObservation::Observed(
            mimux_models::agents::AgentStatuses::try_new(vec![remote]).unwrap()
        )
    );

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
