#![cfg(unix)]
#![allow(clippy::unwrap_used, reason = "test setup and assertions")]

//! Drives agent reports, snapshots, answers, linked tasks, and another host's agents through a
//! real server with stubbed `tmux` and `ssh`, naming tasks from its tasks module.

use std::{
    os::unix::fs::MetadataExt as _,
    path::{Path, PathBuf},
    process::Child,
    time::Duration,
};

use mimux_models::{
    agents::{
        AgentAnswer, AgentConversationId, AgentEvent, AgentHarness, AgentReport, AgentStatus,
        AgentStep, AgentTaskId, AgentTaskIds, AgentText, AgentThreadKey, AgentTime, AgentToolName,
        AgentsSnapshot,
    },
    terminal_activity::TerminalPaneId,
};
use mimux_wire::{
    agents::{AgentAnswerRequest, session_environment::AgentReportPanes},
    pb::{self, agent_service_client::AgentServiceClient},
};
use prost::Message as _;
use support::Channel;

use crate::support;

mod other_hosts;
mod reports;
mod restarts;
mod sync;
mod thread_lifecycle;

const FIXTURE_RUNNER: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../mimux-infra/tests/fixtures/tmux"
);

/// Lists the panes in `panes` beside it, shows the screen in `screen`, and records typed keys in
/// `keys`.
const TMUX_FIXTURE: &str = r#"
root=$(dirname "$0")
case "$*" in
  *list-panes*) cat "$root/panes" ;;
  *capture-pane*) cat "$root/screen" 2>/dev/null || true ;;
  *send-keys*) printf '%s\n' "$*" >> "$root/keys" ;;
esac
"#;

/// Streams the frames in `remote-agents` as the other host's agents, as a Mimux that predates
/// replication does, recording each watch's command in `agent-watches`, and records answers,
/// refusing them as a host whose question dialog stays open does while `answer-dialog-open` holds
/// its refusal.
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
  *"'mimux' 'agents' 'answer'"*)
    printf '%s\n' "$remote" >> "$root/answers"
    if test -f "$root/answer-dialog-open"; then
      printf 'ERROR_REASON_AGENT_DIALOG_OPEN\n'
      printf 'mimux: %s\n' "$(cat "$root/answer-dialog-open")" >&2
      exit 4
    fi ;;
  *"'mimux' 'terminal' 'panes' '--json'"*)
    if test -f "$root/sessions-offline"; then printf 'mimux: the server is not running\n' >&2; exit 5; fi
    printf '[{"session_name":"notes","panes":[{"pane_id":"%%1","active":true,"foreground_command":"zsh","title":null}]}]' ;;
  *) ;;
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

    /// Shows `screen` as the text of every pane's screen.
    fn show_screen(&self, screen: &str) {
        let bin = self.bin();
        std::fs::write(bin.join("screen.next"), screen).unwrap();
        std::fs::rename(bin.join("screen.next"), bin.join("screen")).unwrap();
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
        let request = AgentReport {
            thread,
            pane: AgentReportPanes::tmux(socket.to_owned(), TerminalPaneId::new(pane)),
            observed_at: AgentTime::from_unix_micros(at),
            tasks: AgentTaskIds::try_new(vec![
                AgentTaskId::try_new("MUX-0290".to_owned()).unwrap(),
            ])
            .unwrap(),
            claude_home: None,
            working_directory: None,
            event,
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

fn spawn_server(port: u16, root: &Path, timers: support::RemoteHostTimerDivisor) -> Child {
    support::migrate_data_home(&root.join("xdg-data"));
    support::seed_tasks(
        &root.join("xdg-data"),
        "MUX",
        &root.join("tasks"),
        &[("MUX-0290", "agents: report state")],
    );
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
        .args(timers.server_args())
        .env("MIMUX_CONFIG", root.join("config.toml"))
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap()
}

/// A server with another host whose Mimux streams `remote_frames`, or with no other hosts.
async fn fixture(remote_frames: Option<&[u8]>) -> AgentFixture {
    fixture_with_agent_connection(remote_frames, false, support::RemoteHostTimerDivisor::WHOLE)
        .await
}

async fn fixture_with_agent_connection(
    remote_frames: Option<&[u8]>,
    agents_offline: bool,
    timers: support::RemoteHostTimerDivisor,
) -> AgentFixture {
    let root = tempfile::tempdir().unwrap();
    let bin = root.path().join("bin");
    std::fs::create_dir(&bin).unwrap();
    install(&bin, "tmux", TMUX_FIXTURE);
    install(&bin, "ssh", SSH_FIXTURE);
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
    let server = support::spawn_on_free_port(|port| spawn_server(port, root.path(), timers));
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
