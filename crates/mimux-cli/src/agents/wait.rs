//! `mimux agents wait`: follows this machine's agents until one in the named sessions waits on its
//! owner, is done, or failed, or its thread ends, or a named session goes away, then prints the
//! named sessions' agents.

use std::{fmt, str::FromStr, time::Duration};

use clap::Args;
use mimux_client::{MimuxClient, request, streaming::StreamConnection};
use mimux_models::{
    SessionName,
    agents::{
        AgentActivity, AgentActivityRevision, AgentConversationId, AgentStatus, AgentStatuses,
        AgentTurnsTaken, AgentsSnapshot,
    },
    connections::ConfiguredServerPort,
};
use mimux_wire::{agents::follow_agents, pb};
use serde::Serialize;
use tokio::time::{Instant, MissedTickBehavior};

use super::threads::harness_name;
use crate::{
    error::Error,
    output::{ExitCode, Outcome},
    rpc,
};

const SCHEMA_VERSION: u8 = 1;
const WAIT_SECONDS_DEFAULT: &str = "3600";
const WAIT_SECONDS_MAX: u64 = 24 * 60 * 60;
/// How often the wait lists this machine's sessions, since the agents stream does not tell when a
/// session without agents goes away.
const SESSIONS_LIST_INTERVAL: Duration = Duration::from_secs(2);
/// Separates a [`WaitToken`]'s conversation, activity revision, and state.
const TOKEN_SEPARATOR: char = ':';

#[derive(Debug, Args)]
pub(super) struct WaitArguments {
    /// A session on this machine whose agents to wait on; repeat it or list several.
    #[arg(
        long = "session",
        value_name = "NAME",
        required = true,
        num_args = 1..,
        value_parser = crate::terminal::parse_session_name
    )]
    sessions: Vec<SessionName>,
    /// The `token` of an agent a previous wait printed, already handled or left waiting on
    /// purpose: the wait ignores that agent until its activity revision or state changes, or
    /// another conversation takes its place. Repeat it for each such agent.
    #[arg(long = "seen", value_name = "TOKEN")]
    seen: Vec<WaitToken>,
    /// Stop waiting after this many seconds, 1 to 86400, connecting to the server included.
    #[arg(
        long = "timeout-seconds",
        value_name = "SECONDS",
        default_value = WAIT_SECONDS_DEFAULT,
        value_parser = parse_timeout
    )]
    timeout: Duration,
}

fn parse_timeout(value: &str) -> Result<Duration, String> {
    value
        .parse()
        .ok()
        .filter(|seconds| (1..=WAIT_SECONDS_MAX).contains(seconds))
        .map(Duration::from_secs)
        .ok_or_else(|| format!("the timeout is 1 to {WAIT_SECONDS_MAX} seconds"))
}

pub(super) async fn wait(
    port: ConfiguredServerPort,
    arguments: WaitArguments,
) -> Result<Outcome, Error> {
    let deadline = Instant::now() + arguments.timeout;
    let mut watch = SessionWatch::new(arguments.sessions, arguments.seen);
    let outcome = match tokio::time::timeout_at(deadline, connect(port, &watch.sessions)).await {
        Err(_) => WaitOutcome::TimedOut,
        Ok(connection) => {
            let (client, connection) = connection?;
            let outcome = follow(&client, &connection, &mut watch, deadline).await;
            connection.close().await;
            outcome?
        }
    };
    let code = match outcome {
        WaitOutcome::Settled | WaitOutcome::Ended => ExitCode::Success,
        WaitOutcome::TimedOut => ExitCode::Inactive,
    };
    Outcome::json(code, &watch.report(outcome))
}

/// Opens the client and its stream connection, after checking that this machine runs each of
/// `sessions`.
async fn connect(
    port: ConfiguredServerPort,
    sessions: &[SessionName],
) -> Result<(MimuxClient, StreamConnection), Error> {
    let client = rpc::connect(port).await?;
    let running = running_sessions(&client).await?;
    let missing: Vec<String> = sessions
        .iter()
        .map(ToString::to_string)
        .filter(|session| !running.contains(session))
        .collect();
    if !missing.is_empty() {
        return Err(Error::NotFound(format!(
            "this machine runs no session named {}",
            missing.join(", ")
        )));
    }
    let connection = rpc::open_stream_connection(&client, port).await?;
    Ok((client, connection))
}

async fn running_sessions(client: &MimuxClient) -> Result<Vec<String>, Error> {
    Ok(client
        .terminal_sessions()
        .list_terminal_sessions(request(pb::ListTerminalSessionsRequest {}))
        .await
        .map_err(|status| rpc::error(&status))?
        .into_inner()
        .session_names)
}

/// Follows the agents stream, listing this machine's sessions every
/// [`SESSIONS_LIST_INTERVAL`], until `watch` settles or `deadline` passes.
async fn follow(
    client: &MimuxClient,
    connection: &StreamConnection,
    watch: &mut SessionWatch,
    deadline: Instant,
) -> Result<WaitOutcome, Error> {
    let opened = tokio::time::timeout_at(
        deadline,
        connection.open(pb::stream_open::Request::Agents(pb::WatchAgentsRequest {
            local_only: true,
            changes: true,
            ..pb::WatchAgentsRequest::default()
        })),
    )
    .await;
    let Ok(opened) = opened else {
        return Ok(WaitOutcome::TimedOut);
    };
    let mut stream = opened.map_err(|error| rpc::stream_error(&error))?;
    let mut snapshot: Option<AgentsSnapshot> = None;
    let mut sessions_list = tokio::time::interval_at(
        Instant::now() + SESSIONS_LIST_INTERVAL,
        SESSIONS_LIST_INTERVAL,
    );
    sessions_list.set_missed_tick_behavior(MissedTickBehavior::Delay);
    loop {
        let event = tokio::time::timeout_at(deadline, async {
            tokio::select! {
                message = stream.message::<pb::WatchAgentsResponse>() => Some(message),
                _ = sessions_list.tick() => None,
            }
        })
        .await;
        let Ok(event) = event else {
            return Ok(WaitOutcome::TimedOut);
        };
        let Some(message) = event else {
            let running = tokio::time::timeout_at(deadline, running_sessions(client)).await;
            let Ok(running) = running else {
                return Ok(WaitOutcome::TimedOut);
            };
            if let Some(outcome) = watch.observe_sessions(&running?) {
                return Ok(outcome);
            }
            continue;
        };
        let response = message
            .map_err(|error| rpc::stream_error(&error))?
            .ok_or_else(|| Error::Unavailable("the server ended the agent stream".to_owned()))?;
        let followed = follow_agents(snapshot.as_ref(), response)
            .map_err(|error| Error::Unexpected(format!("Mimux sent invalid agents: {error}")))?;
        if let Some(outcome) = watch.observe(&followed.local) {
            return Ok(outcome);
        }
        snapshot = Some(followed);
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
enum WaitOutcome {
    /// An agent of the named sessions waits on its owner, is done, failed, or went silent.
    Settled,
    /// The thread of an agent seen in the named sessions ended, or a named session went away.
    Ended,
    TimedOut,
}

/// What a wait reports of an agent, as its output names it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum WaitState {
    Working,
    Waiting,
    /// Done while subagents still work for it.
    Delegating,
    /// Done without having taken a turn, as a session started without a prompt.
    Idle,
    Done,
    Failed,
    /// Its open turn went without a report or a running call long enough to count as silent.
    Silent,
    /// Its thread ended during the wait.
    Ended,
}

impl WaitState {
    const ALL: [Self; 8] = [
        Self::Working,
        Self::Waiting,
        Self::Delegating,
        Self::Idle,
        Self::Done,
        Self::Failed,
        Self::Silent,
        Self::Ended,
    ];

    const fn from_agent(agent: &AgentStatus) -> Self {
        match &agent.activity {
            _ if agent.silent_since.is_some() => Self::Silent,
            AgentActivity::Working => Self::Working,
            AgentActivity::Waiting(_) => Self::Waiting,
            AgentActivity::Done(_) if agent.is_delegating() => Self::Delegating,
            AgentActivity::Done(_) if matches!(agent.turns_taken(), AgentTurnsTaken::None) => {
                Self::Idle
            }
            AgentActivity::Done(_) => Self::Done,
            AgentActivity::Errored(_) => Self::Failed,
        }
    }

    const fn name(self) -> &'static str {
        match self {
            Self::Working => "working",
            Self::Waiting => "waiting",
            Self::Delegating => "delegating",
            Self::Idle => "idle",
            Self::Done => "done",
            Self::Failed => "failed",
            Self::Silent => "silent",
            Self::Ended => "ended",
        }
    }

    /// Whether the agent no longer works for its owner: it waits on them, is done with no
    /// subagent left working for it, failed, or went silent.
    const fn settles(self) -> bool {
        matches!(
            self,
            Self::Waiting | Self::Done | Self::Failed | Self::Silent
        )
    }
}

/// Names an agent as one wait saw it: its conversation, activity revision, and state, as
/// `<conversation>:<revision>:<state>`. A revision counts each change of the agent's activity,
/// but a done agent's subagents start and finish without one, so the state tells delegating from
/// done.
#[derive(Clone, Debug, Eq, PartialEq)]
struct WaitToken {
    conversation: AgentConversationId,
    revision: AgentActivityRevision,
    state: WaitState,
}

impl WaitToken {
    fn new(agent: &AgentStatus, state: WaitState) -> Self {
        Self {
            conversation: agent.thread.conversation.clone(),
            revision: agent.activity_revision,
            state,
        }
    }
}

impl fmt::Display for WaitToken {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "{}{TOKEN_SEPARATOR}{}{TOKEN_SEPARATOR}{}",
            self.conversation,
            self.revision.get(),
            self.state.name()
        )
    }
}

impl FromStr for WaitToken {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        let invalid = || {
            format!("`{value}` is not a token a wait printed, `<conversation>:<revision>:<state>`")
        };
        let mut parts = value.split(TOKEN_SEPARATOR);
        let (Some(conversation), Some(revision), Some(state), None) =
            (parts.next(), parts.next(), parts.next(), parts.next())
        else {
            return Err(invalid());
        };
        Ok(Self {
            conversation: AgentConversationId::try_new(conversation.to_owned())
                .map_err(|_| invalid())?,
            revision: AgentActivityRevision::new(revision.parse().map_err(|_| invalid())?),
            state: WaitState::ALL
                .into_iter()
                .find(|known| known.name() == state)
                .ok_or_else(invalid)?,
        })
    }
}

/// The named sessions' agents as last seen, with those whose thread ended since, the sessions that
/// went away, and the tokens of agents the caller already handled.
struct SessionWatch {
    sessions: Vec<SessionName>,
    sessions_gone: Vec<SessionName>,
    seen: Vec<WaitToken>,
    agents: Vec<WatchedAgent>,
}

struct WatchedAgent {
    status: AgentStatus,
    state: WaitState,
}

impl WatchedAgent {
    fn token(&self) -> WaitToken {
        WaitToken::new(&self.status, self.state)
    }
}

impl SessionWatch {
    fn new(sessions: Vec<SessionName>, seen: Vec<WaitToken>) -> Self {
        let mut unique = Vec::with_capacity(sessions.len());
        for session in sessions {
            if !unique.contains(&session) {
                unique.push(session);
            }
        }
        Self {
            sessions: unique,
            sessions_gone: Vec::new(),
            seen,
            agents: Vec::new(),
        }
    }

    /// Takes this machine's latest agents, and returns why the wait ends, if it does.
    fn observe(&mut self, agents: &AgentStatuses) -> Option<WaitOutcome> {
        let mut watched: Vec<_> = agents
            .as_slice()
            .iter()
            .filter(|agent| self.sessions.contains(&agent.session))
            .map(|agent| WatchedAgent {
                status: agent.clone(),
                state: WaitState::from_agent(agent),
            })
            .collect();
        let settled = watched
            .iter()
            .any(|agent| agent.state.settles() && !self.seen.contains(&agent.token()));
        let ended: Vec<_> = self
            .agents
            .drain(..)
            .filter(|seen| {
                !agents
                    .as_slice()
                    .iter()
                    .any(|agent| agent.thread == seen.status.thread)
            })
            .map(|seen| WatchedAgent {
                status: seen.status,
                state: WaitState::Ended,
            })
            .collect();
        let thread_ended = !ended.is_empty();
        watched.extend(ended);
        self.agents = watched;
        if settled {
            Some(WaitOutcome::Settled)
        } else if thread_ended {
            Some(WaitOutcome::Ended)
        } else {
            None
        }
    }

    /// Takes the names of the sessions this machine runs, and ends the wait when a named one is
    /// gone, with its agents' threads ended.
    fn observe_sessions(&mut self, running: &[String]) -> Option<WaitOutcome> {
        self.sessions_gone = self
            .sessions
            .iter()
            .filter(|session| !running.contains(&session.to_string()))
            .cloned()
            .collect();
        if self.sessions_gone.is_empty() {
            return None;
        }
        for agent in &mut self.agents {
            if self.sessions_gone.contains(&agent.status.session) {
                agent.state = WaitState::Ended;
            }
        }
        Some(WaitOutcome::Ended)
    }

    fn report(&self, outcome: WaitOutcome) -> WaitReport {
        WaitReport {
            schema_version: SCHEMA_VERSION,
            outcome,
            sessions: self
                .sessions
                .iter()
                .map(|session| SessionRecord {
                    session: session.to_string(),
                    running: !self.sessions_gone.contains(session),
                    agents: self
                        .agents
                        .iter()
                        .filter(|agent| agent.status.session == *session)
                        .map(AgentRecord::from)
                        .collect(),
                })
                .collect(),
        }
    }
}

#[derive(Serialize)]
struct WaitReport {
    schema_version: u8,
    outcome: WaitOutcome,
    sessions: Vec<SessionRecord>,
}

#[derive(Serialize)]
struct SessionRecord {
    session: String,
    /// False once the session went away during the wait.
    running: bool,
    agents: Vec<AgentRecord>,
}

#[derive(Serialize)]
struct AgentRecord {
    harness: &'static str,
    conversation: String,
    pane: String,
    /// `working`, `waiting`, `delegating`, `idle`, `done`, `failed`, `silent`, or `ended`.
    state: &'static str,
    /// The activity revision an answer names.
    revision: u64,
    /// What `--seen` takes to ignore the agent until it changes.
    token: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    title: Option<String>,
}

impl From<&WatchedAgent> for AgentRecord {
    fn from(agent: &WatchedAgent) -> Self {
        let status = &agent.status;
        Self {
            harness: harness_name(status.thread.harness),
            conversation: status.thread.conversation.to_string(),
            pane: format!("%{}", status.pane.get()),
            state: agent.state.name(),
            revision: status.activity_revision.get(),
            token: agent.token().to_string(),
            title: status.title.as_ref().map(ToString::to_string),
        }
    }
}

#[cfg(test)]
mod tests {
    use mimux_models::{
        agents::{AgentHarness, AgentThreadKey, AgentTime, AgentTurnEnding},
        terminal_activity::TerminalPaneId,
    };

    use super::*;

    fn agent(conversation: &str, session: &str, activity: AgentActivity) -> AgentStatus {
        AgentStatus {
            thread: AgentThreadKey {
                harness: AgentHarness::ClaudeCode,
                conversation: AgentConversationId::try_new(conversation.to_owned()).unwrap(),
            },
            session: SessionName::try_new(session.to_owned()).unwrap(),
            pane: TerminalPaneId::new(1),
            activity,
            activity_revision: AgentActivityRevision::new(0),
            step: None,
            turn_started_at: None,
            activity_changed_at: AgentTime::from_unix_micros(0),
            context: None,
            tasks: Vec::new(),
            running_tool: None,
            answering: false,
            live_subagents: 0,
            live_subagent_types: Vec::new(),
            prompt_cache: None,
            context_tokens: None,
            title: None,
            claude_home: None,
            silent_since: None,
            typed_answer: None,
            retrying: false,
            turn_questions: None,
        }
    }

    fn done(conversation: &str, revision: u64, live_subagents: u32) -> AgentStatus {
        let mut agent = agent(
            conversation,
            "work",
            AgentActivity::Done(Some(AgentTurnEnding::Answered)),
        );
        agent.activity_revision = AgentActivityRevision::new(revision);
        agent.live_subagents = live_subagents;
        agent
    }

    fn statuses(agents: Vec<AgentStatus>) -> AgentStatuses {
        AgentStatuses::try_new(agents).unwrap()
    }

    fn watch(seen: &[&str]) -> SessionWatch {
        SessionWatch::new(
            vec![SessionName::try_new("work".to_owned()).unwrap()],
            seen.iter().map(|token| token.parse().unwrap()).collect(),
        )
    }

    #[test]
    fn a_delegating_agent_and_other_sessions_keep_the_wait() {
        let mut watch = watch(&[]);
        let mut delegating = agent("c-1", "work", AgentActivity::Done(None));
        delegating.live_subagents = 1;
        let elsewhere = agent(
            "c-2",
            "other",
            AgentActivity::Done(Some(AgentTurnEnding::Answered)),
        );
        assert_eq!(watch.observe(&statuses(vec![delegating, elsewhere])), None);
        assert_eq!(
            watch.observe(&statuses(vec![agent(
                "c-1",
                "work",
                AgentActivity::Done(Some(AgentTurnEnding::Answered))
            )])),
            Some(WaitOutcome::Settled)
        );
    }

    #[test]
    fn an_agent_that_never_took_a_turn_keeps_the_wait_until_its_first_turn_ends() {
        let mut watch = watch(&[]);
        let unprompted = agent("c-1", "work", AgentActivity::Done(None));
        assert_eq!(watch.observe(&statuses(vec![unprompted])), None);
        assert_eq!(watch.agents[0].token().to_string(), "c-1:0:idle");
        assert_eq!(
            watch.observe(&statuses(vec![done("c-1", 2, 0)])),
            Some(WaitOutcome::Settled)
        );
    }

    #[test]
    fn a_seen_agent_counts_again_once_its_revision_state_or_conversation_changes() {
        let mut seen = watch(&["c-1:2:done"]);
        assert_eq!(seen.observe(&statuses(vec![done("c-1", 2, 0)])), None);
        assert_eq!(seen.observe(&statuses(vec![done("c-1", 2, 1)])), None);
        assert_eq!(
            seen.observe(&statuses(vec![done("c-1", 3, 0)])),
            Some(WaitOutcome::Settled)
        );
        assert_eq!(
            watch(&["c-1:2:done"]).observe(&statuses(vec![done("c-2", 2, 0)])),
            Some(WaitOutcome::Settled)
        );
        // A done agent's subagents finish without a new revision.
        assert_eq!(
            watch(&["c-1:2:delegating"]).observe(&statuses(vec![done("c-1", 2, 0)])),
            Some(WaitOutcome::Settled)
        );
    }

    #[test]
    fn a_named_session_going_away_ends_the_wait_with_its_agents_ended() {
        let mut watch = SessionWatch::new(
            vec![
                SessionName::try_new("work".to_owned()).unwrap(),
                SessionName::try_new("other".to_owned()).unwrap(),
            ],
            Vec::new(),
        );
        watch.observe(&statuses(vec![agent(
            "c-1",
            "work",
            AgentActivity::Working,
        )]));
        let running = ["work".to_owned(), "other".to_owned(), "more".to_owned()];
        assert_eq!(watch.observe_sessions(&running), None);
        assert_eq!(
            watch.observe_sessions(&running[1..]),
            Some(WaitOutcome::Ended)
        );
        let report = watch.report(WaitOutcome::Ended);
        let sessions: Vec<_> = report
            .sessions
            .iter()
            .map(|record| {
                let states: Vec<_> = record.agents.iter().map(|agent| agent.state).collect();
                (record.session.as_str(), record.running, states)
            })
            .collect();
        assert_eq!(
            sessions,
            [("work", false, vec!["ended"]), ("other", true, vec![])]
        );
    }

    #[test]
    fn tokens_name_the_conversation_revision_and_state() {
        let mut watch = watch(&[]);
        watch.observe(&statuses(vec![done("c-1", 7, 1)]));
        let token = watch.agents[0].token();
        assert_eq!(token.to_string(), "c-1:7:delegating");
        assert_eq!("c-1:7:delegating".parse::<WaitToken>(), Ok(token));
        for invalid in [
            "c-1:7",
            "c-1:7:done:1",
            "c-1:seven:done",
            "c 1:7:done",
            "c-1:7:asleep",
        ] {
            assert!(invalid.parse::<WaitToken>().is_err(), "{invalid}");
        }
    }
}
