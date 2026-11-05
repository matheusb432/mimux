//! Answers an agent's pending `AskUserQuestion` from a desk panel, through the server, which types
//! the answers into the agent's dialog only while the agent still shows the question the panel was
//! opened for; closing the panel any other way leaves the question to the terminal dialog. A
//! question gets one panel at a time, whether the pet or the dashboard opened it.

mod form;
mod panel;
mod style;

use std::{
    fs::DirBuilder,
    os::unix::fs::DirBuilderExt,
    path::Path,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

use anyhow::Context;
use clap::Args;
use mimux_models::agents::AgentActivityRevision;

use self::panel::PanelSetup;
use crate::{
    desk, executable,
    lock_file::{self, HeldLock},
    panel_window::{PlacementArguments, parse_session_id, place::Placement},
    question::PendingQuestion,
    report::SessionId,
    server_link::{ServerLink, ServerReach, sessions::SessionReports},
};

const PANEL_LOCK_DIRECTORY_NAME: &str = "answer-panels";
/// How long the panel waits for the server's first agents before giving the question up.
const FIRST_SNAPSHOT_WAIT_MAX: Duration = Duration::from_secs(3);
const FIRST_SNAPSHOT_POLL_INTERVAL: Duration = Duration::from_millis(50);

#[derive(Args, Debug)]
pub struct AskArguments {
    /// The session whose question this answers.
    #[arg(long = "session", value_name = "SESSION_ID", value_parser = parse_session_id)]
    session_id: SessionId,
    /// The agent's activity revision that asked the question.
    #[arg(long)]
    revision: u64,
    #[command(flatten)]
    placement: PlacementArguments,
}

/// The command that opens the answer panel for one question, beside Clawd when `placement` says
/// where he is. The caller decides where its output goes.
pub fn ask_command(
    session_id: &SessionId,
    revision: AgentActivityRevision,
    placement: Option<Placement>,
) -> Command {
    let mut command = executable::command();
    command
        .arg("ask")
        .arg("--session")
        .arg(session_id.as_str())
        .arg("--revision")
        .arg(revision.get().to_string())
        .args(placement.map(Placement::arguments).into_iter().flatten())
        // The panel runs under X11 like Clawd, so it can stay above him.
        .env_remove("WAYLAND_DISPLAY")
        .stdin(Stdio::null());
    command
}

pub fn ask(arguments: &AskArguments) -> anyhow::Result<()> {
    let runtime_directory = desk::runtime_directory()?;
    let revision = AgentActivityRevision::new(arguments.revision);
    let Some(_panel_lock) = take_panel_lock(&runtime_directory, &arguments.session_id, revision)?
    else {
        eprintln!(
            "an answer panel for session {} is already open",
            arguments.session_id.as_str()
        );
        return Ok(());
    };
    let link = ServerLink::start()?;
    let Some(question) = first_question(&link, &arguments.session_id, revision)? else {
        return Ok(());
    };
    panel::run(PanelSetup {
        question,
        session_id: arguments.session_id.clone(),
        link: std::sync::Arc::new(link),
        placement: arguments.placement.placement(),
    })
}

/// The question once the server's first agents arrive, or `None` when the agent no longer asks it.
fn first_question(
    link: &ServerLink,
    session_id: &SessionId,
    revision: AgentActivityRevision,
) -> anyhow::Result<Option<PendingQuestion>> {
    let deadline = Instant::now() + FIRST_SNAPSHOT_WAIT_MAX;
    loop {
        let state = link.state();
        match state.reach {
            ServerReach::Reached => {
                return Ok(pending_question(&state.agents, session_id, revision));
            }
            ServerReach::Lost(lost) => {
                anyhow::bail!("Mimux's server is not running: {}", lost.cause)
            }
            ServerReach::Connecting => {}
        }
        anyhow::ensure!(
            Instant::now() < deadline,
            "Mimux's server did not answer in time"
        );
        std::thread::sleep(FIRST_SNAPSHOT_POLL_INTERVAL);
    }
}

/// The question `session_id`'s agent asks at `revision`, while it still does.
pub fn pending_question(
    agents: &mimux_models::agents::AgentsSnapshot,
    session_id: &SessionId,
    revision: AgentActivityRevision,
) -> Option<PendingQuestion> {
    SessionReports::default()
        .reports(agents)
        .remove(session_id)?
        .question
        .filter(|question| question.revision == revision)
}

/// Why `session_id`'s agent cannot be seen now: the server cannot reach its host, or has not yet.
pub fn unobserved_host(
    agents: &mimux_models::agents::AgentsSnapshot,
    session_id: &SessionId,
) -> Option<String> {
    use mimux_models::agents::RemoteHostAgentsObservation;

    let host = session_id.agent()?.host?;
    let remote = agents
        .remote_hosts
        .iter()
        .find(|remote| remote.host == host)?;
    match &remote.observation {
        RemoteHostAgentsObservation::Pending => Some(format!("Reaching {host}…")),
        RemoteHostAgentsObservation::Unreachable(reason) => {
            Some(format!("Cannot reach {host}: {reason}"))
        }
        RemoteHostAgentsObservation::Observed(_) => None,
    }
}

/// The lock a question's one panel holds, or `None` while another panel holds it.
fn take_panel_lock(
    runtime_directory: &Path,
    session_id: &SessionId,
    revision: AgentActivityRevision,
) -> anyhow::Result<Option<HeldLock>> {
    let directory = runtime_directory.join(PANEL_LOCK_DIRECTORY_NAME);
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&directory)
        .with_context(|| format!("could not create {}", directory.display()))?;
    let name = format!(
        "{}-{}.lock",
        session_id.as_str().replace('/', "%"),
        revision.get()
    );
    lock_file::take_exclusive_lock(&directory.join(name))
}

#[cfg(test)]
mod tests {
    use std::ffi::OsStr;

    use clap::Parser;

    use super::*;

    #[derive(Parser)]
    struct AskCommandLine {
        #[command(flatten)]
        arguments: AskArguments,
    }

    fn session(text: &str) -> SessionId {
        SessionId::parse(text).unwrap()
    }

    #[test]
    fn parses_every_argument_into_its_type() {
        let command = AskCommandLine::try_parse_from([
            "ask",
            "--session",
            "gus/3f9c2a1e-garden",
            "--revision",
            "7",
            "--near",
            "100,900,480,120",
            "--monitor",
            "0,0,1920,1080",
        ])
        .unwrap();

        assert_eq!(command.arguments.session_id.as_str(), "gus/3f9c2a1e-garden");
        assert_eq!(command.arguments.revision, 7);
        let placement = command.arguments.placement.placement().unwrap();
        assert_eq!(placement.near.width_px, 480);
        assert_eq!(placement.monitor.height_px, 1080);
    }

    #[test]
    fn rejects_a_session_that_names_no_agent() {
        for session in ["", "gus/", "a b", "-oProxyCommand=x/c1"] {
            let parsed =
                AskCommandLine::try_parse_from(["ask", "--session", session, "--revision", "1"]);

            assert!(parsed.is_err(), "{session}");
        }
    }

    #[test]
    fn the_ask_command_parses_back_into_its_arguments() {
        let placement = Placement {
            near: "-1820,900,480,120".parse().unwrap(),
            monitor: "-1920,0,1920,1080".parse().unwrap(),
        };
        let command = ask_command(
            &session("3f9c2a1e-garden"),
            AgentActivityRevision::new(7),
            Some(placement),
        );
        let arguments: Vec<&OsStr> = command.get_args().collect();

        assert_eq!(arguments.first().copied(), Some(OsStr::new("ask")));
        let parsed = AskCommandLine::try_parse_from(arguments).unwrap();
        assert_eq!(parsed.arguments.session_id.as_str(), "3f9c2a1e-garden");
        assert_eq!(parsed.arguments.revision, 7);
        assert_eq!(parsed.arguments.placement.placement(), Some(placement));
        assert!(
            command
                .get_envs()
                .any(|(name, value)| name == "WAYLAND_DISPLAY" && value.is_none())
        );
    }

    #[test]
    fn a_question_gets_one_panel_at_a_time() {
        let directory = tempfile::tempdir().unwrap();
        let garden = session("gus/c1");
        let revision = AgentActivityRevision::new(4);

        let first = take_panel_lock(directory.path(), &garden, revision).unwrap();
        assert!(first.is_some());
        assert!(
            take_panel_lock(directory.path(), &garden, revision)
                .unwrap()
                .is_none()
        );
        assert!(
            take_panel_lock(directory.path(), &garden, AgentActivityRevision::new(5))
                .unwrap()
                .is_some()
        );

        drop(first);
        assert!(
            take_panel_lock(directory.path(), &garden, revision)
                .unwrap()
                .is_some()
        );
    }

    #[test]
    fn a_host_the_server_cannot_see_keeps_its_agents_question_open() {
        use mimux_models::{
            RemoteHost,
            agents::{
                AgentStatuses, AgentsSnapshot, RemoteHostAgents, RemoteHostAgentsObservation,
            },
        };

        let snapshot = |observation| AgentsSnapshot {
            remote_hosts: vec![RemoteHostAgents {
                connection: mimux_models::RemoteHostConnection::default(),
                host: RemoteHost::try_new("gus".to_owned()).unwrap(),
                observation,
            }],
            ..AgentsSnapshot::default()
        };

        assert_eq!(
            unobserved_host(
                &snapshot(RemoteHostAgentsObservation::Unreachable(
                    "timed out".to_owned()
                )),
                &session("gus/c1")
            )
            .as_deref(),
            Some("Cannot reach gus: timed out")
        );
        assert!(
            unobserved_host(
                &snapshot(RemoteHostAgentsObservation::Pending),
                &session("gus/c1")
            )
            .is_some()
        );
        let observed = snapshot(RemoteHostAgentsObservation::Observed(
            AgentStatuses::default(),
        ));
        assert_eq!(unobserved_host(&observed, &session("gus/c1")), None);
        assert_eq!(unobserved_host(&observed, &session("c1")), None);
    }
}
