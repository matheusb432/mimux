//! What agents keep across a server restart: subagents, spooled reports, revisions, closed and
//! dead threads; and the server's refusal to start without its machine's name.

use std::path::PathBuf;
#[cfg(target_os = "linux")]
use std::process::Child;

use mimux_application::agents::{agent_thread_store::StoredAgentThread, get_agent_thread};
#[cfg(target_os = "linux")]
use mimux_models::agents::AgentActivity;
use mimux_models::{
    agents::{
        AgentEvent, AgentReport, AgentSessionStartSource, AgentStatus, AgentSubagent,
        AgentSubagentId, AgentSubagentType, AgentTaskIds, AgentThreadKey, AgentTime,
    },
    terminal_activity::TerminalPaneId,
};
use mimux_wire::agents::session_environment::AgentReportPanes;

use super::{
    AgentFixture, fixture, local_agent,
    reports::{ask_questions, dialog_open, whole_call},
    snapshot_where, spawn_server, thread, watch,
};
use crate::support;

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
        let server = self
            .server
            .restart(|port| spawn_server(port, &root, support::RemoteHostTimerDivisor::WHOLE));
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
        mimux_wire::agents::report_spool::encode_spooled_report(&AgentReport {
            thread: thread(),
            pane: AgentReportPanes::tmux(self.socket(), TerminalPaneId::new(3)),
            observed_at: AgentTime::from_unix_micros(at),
            tasks: AgentTaskIds::default(),
            claude_home: None,
            working_directory: None,
            event,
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
                message: None,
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
async fn an_answer_typed_into_a_dialog_left_open_still_refuses_another_after_a_restart() {
    let fixture = fixture(None).await;
    let mut stream = watch(&fixture, true).await;
    let revision = ask_questions(&fixture, &mut stream).await;
    let still_open = fixture
        .answer(None, revision, whole_call("1;0"))
        .await
        .unwrap_err();
    assert!(dialog_open(&still_open), "{still_open:?}");
    drop(stream);

    let fixture = fixture.restart().await;
    let mut stream = watch(&fixture, true).await;
    let restored = snapshot_where(&mut stream, |snapshot| local_agent(snapshot).is_some()).await;
    let agent = local_agent(&restored).unwrap();
    assert!(agent.typed_answer.is_some(), "{agent:?}");
    assert_eq!(agent.activity_revision.get(), revision);
    let keys = fixture.file("keys");

    let retyped = fixture
        .answer(None, revision, whole_call("0;1"))
        .await
        .unwrap_err();
    assert!(dialog_open(&retyped), "{retyped:?}");
    assert_eq!(fixture.file("keys"), keys, "a refused answer types nothing");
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
    fixture.server = fixture
        .server
        .restart(|port| spawn_server(port, &root, support::RemoteHostTimerDivisor::WHOLE));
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
    fixture.server = fixture
        .server
        .restart(|port| spawn_server(port, &root, support::RemoteHostTimerDivisor::WHOLE));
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
