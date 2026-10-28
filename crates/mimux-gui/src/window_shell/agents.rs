//! The Agents panel, after the MUX-0268 agents panel pick: every Claude Code agent the window's
//! server knows on this machine and its configured hosts, with the agents that need the owner
//! first as cards offering their answers, then working and done agents as compact rows.
//!
//! The panel asks the desktop to answer agents, to open their sessions, and to read their linked
//! tasks through [`AgentRequest`]s, which [`AgentReply`]s answer.

use std::{collections::HashMap, path::PathBuf, time::Duration};

use mimux_models::{
    HostSession, RemoteHost,
    agents::{
        AgentActivity, AgentActivityRevision, AgentAnswer, AgentAnswerChoices, AgentContextUse,
        AgentElapsed, AgentKey, AgentPending, AgentTaskId, AgentTime, AgentsOverview,
        AgentsSnapshot, HostedAgent, RemoteHostAgentsObservation,
    },
};
use mimux_wire::agents::AgentAnswerRequest;

/// How long a card shows why its answer failed.
const NOTICE_DURATION: Duration = Duration::from_secs(8);

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct AgentRequestId(u64);

/// What the panel asks of the desktop.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AgentRequest {
    pub id: AgentRequestId,
    pub kind: AgentRequestKind,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum AgentRequestKind {
    /// Opens the agent's session in a tab, adding its project to the profile when needed.
    Open(HostSession),
    Answer(AgentAnswerRequest),
    /// Reads a linked task from this machine's pwf.
    Task(AgentTaskId),
}

#[derive(Debug)]
pub struct AgentReply {
    pub id: AgentRequestId,
    pub outcome: AgentOutcome,
}

#[derive(Debug)]
pub enum AgentOutcome {
    Done,
    Task(AgentTaskDetails),
    /// The request failed; the message explains how.
    Failed(String),
}

/// A linked task's status and body, and its file on this machine.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AgentTaskDetails {
    pub title: String,
    pub status: String,
    pub body: String,
    pub path: PathBuf,
}

/// What a request was for, so its reply lands on the right card or popover.
#[derive(Clone, Debug)]
enum Pending {
    Answer(AgentKey),
    Open,
    Task(AgentTaskId),
}

/// Why an agent's last answer, or an open, failed.
#[derive(Clone, Debug)]
struct Notice {
    key: Option<AgentKey>,
    message: String,
    until: AgentTime,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum AgentTaskState {
    Loading,
    Loaded(AgentTaskDetails),
    Failed(String),
}

/// The task the popover shows.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AgentTaskPopover {
    pub id: AgentTaskId,
    pub state: AgentTaskState,
}

#[derive(Debug, Default)]
pub struct AgentsPanel {
    snapshot: AgentsSnapshot,
    next_request: u64,
    pending: HashMap<AgentRequestId, Pending>,
    notice: Option<Notice>,
    task: Option<AgentTaskPopover>,
}

impl AgentsPanel {
    pub fn observe(&mut self, snapshot: AgentsSnapshot) {
        self.snapshot = snapshot;
    }

    fn request(&mut self, pending: Pending, kind: AgentRequestKind) -> AgentRequest {
        let id = AgentRequestId(self.next_request);
        self.next_request = self.next_request.wrapping_add(1);
        self.pending.insert(id, pending);
        AgentRequest { id, kind }
    }

    /// Answers the agent as it showed at `revision`; `None` while an answer to it is in flight.
    pub fn answer(
        &mut self,
        key: &AgentKey,
        revision: AgentActivityRevision,
        answer: AgentAnswer,
    ) -> Option<AgentRequest> {
        if self.answering(key) {
            return None;
        }
        if self
            .notice
            .as_ref()
            .is_some_and(|notice| notice.key.as_ref() == Some(key))
        {
            self.notice = None;
        }
        let request = AgentAnswerRequest {
            host: key.host.clone(),
            conversation: key.conversation.clone(),
            revision,
            answer,
        };
        Some(self.request(
            Pending::Answer(key.clone()),
            AgentRequestKind::Answer(request),
        ))
    }

    pub fn open(&mut self, session: HostSession) -> AgentRequest {
        self.request(Pending::Open, AgentRequestKind::Open(session))
    }

    /// Shows the task's popover, loading it.
    pub fn show_task(&mut self, id: AgentTaskId) -> AgentRequest {
        self.task = Some(AgentTaskPopover {
            id: id.clone(),
            state: AgentTaskState::Loading,
        });
        self.request(Pending::Task(id.clone()), AgentRequestKind::Task(id))
    }

    pub fn close_task(&mut self) {
        self.task = None;
    }

    /// Applies a reply; `now` starts a failure notice's display.
    pub fn reply(&mut self, reply: AgentReply, now: AgentTime) {
        let Some(pending) = self.pending.remove(&reply.id) else {
            return;
        };
        match (pending, reply.outcome) {
            (Pending::Task(id), outcome) => {
                let Some(task) = self.task.as_mut().filter(|task| task.id == id) else {
                    return;
                };
                task.state = match outcome {
                    AgentOutcome::Task(details) => AgentTaskState::Loaded(details),
                    AgentOutcome::Failed(message) => AgentTaskState::Failed(message),
                    AgentOutcome::Done => AgentTaskState::Failed("pwf sent no task".to_owned()),
                };
            }
            (Pending::Answer(key), AgentOutcome::Failed(message)) => {
                self.notice = Some(Notice {
                    key: Some(key),
                    message,
                    until: later(now, NOTICE_DURATION),
                });
            }
            (Pending::Open, AgentOutcome::Failed(message)) => {
                self.notice = Some(Notice {
                    key: None,
                    message,
                    until: later(now, NOTICE_DURATION),
                });
            }
            (Pending::Answer(_) | Pending::Open, AgentOutcome::Done | AgentOutcome::Task(_)) => {}
        }
    }

    fn answering(&self, key: &AgentKey) -> bool {
        self.pending
            .values()
            .any(|pending| matches!(pending, Pending::Answer(answering) if answering == key))
    }

    /// What the panel draws at `now`; `local_host` names this machine.
    #[must_use]
    pub fn view(&self, now: AgentTime, local_host: &str) -> AgentsPanelView {
        let overview = AgentsOverview::new(&self.snapshot);
        let cards: Vec<_> = overview
            .needs_owner
            .iter()
            .map(|&agent| {
                let row = row_view(agent, now);
                let notice = self.notice_for(Some(&row.key), now);
                let answering = self.answering(&row.key);
                card_view(&agent.status.activity, row, notice, answering)
            })
            .collect();
        let rows = |agents: &[HostedAgent<'_>]| {
            agents
                .iter()
                .map(|&agent| row_view(agent, now))
                .collect::<Vec<_>>()
        };
        let unreachable = overview
            .unreachable
            .iter()
            .map(|(host, reason)| ((*host).clone(), (*reason).to_owned()))
            .collect();
        let observed: Vec<&str> = std::iter::once(local_host)
            .chain(self.snapshot.remote_hosts.iter().filter_map(|remote| {
                matches!(remote.observation, RemoteHostAgentsObservation::Observed(_))
                    .then_some(remote.host.as_ref())
            }))
            .collect();
        AgentsPanelView {
            needs_owner: cards.len(),
            places: places_label(&observed),
            cards,
            working: rows(&overview.working),
            done: rows(&overview.done),
            unreachable,
            notice: self.notice_for(None, now),
            task: self.task.clone(),
        }
    }

    /// The failure shown at `now` for the agent `key` names, or for an open without one.
    fn notice_for(&self, key: Option<&AgentKey>, now: AgentTime) -> Option<String> {
        self.notice
            .as_ref()
            .filter(|notice| notice.until > now && notice.key.as_ref() == key)
            .map(|notice| notice.message.clone())
    }

    /// How many agents wait on the owner or failed, for the header's count.
    #[must_use]
    pub fn needs_owner(&self) -> usize {
        self.snapshot
            .hosted_agents()
            .filter(|agent| agent.status.activity.needs_owner())
            .count()
    }
}

/// What the panel draws.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct AgentsPanelView {
    pub needs_owner: usize,
    /// Where the agents run, such as `on tower and gus`.
    pub places: String,
    /// Waiting agents, oldest first, then failed ones.
    pub cards: Vec<AgentCardView>,
    /// Longest running first.
    pub working: Vec<AgentRowView>,
    /// Most recently done first.
    pub done: Vec<AgentRowView>,
    /// Hosts whose agents are unknown, and why.
    pub unreachable: Vec<(RemoteHost, String)>,
    /// Why opening a session failed.
    pub notice: Option<String>,
    pub task: Option<AgentTaskPopover>,
}

impl AgentsPanelView {
    #[must_use]
    pub fn total(&self) -> usize {
        self.cards.len() + self.working.len() + self.done.len()
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AgentState {
    Working,
    Waiting,
    Done,
    Errored,
}

/// A linked task, with its title once the agent's machine resolved it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AgentTaskLink {
    pub id: AgentTaskId,
    pub title: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AgentRowView {
    pub key: AgentKey,
    pub session: HostSession,
    pub state: AgentState,
    pub revision: AgentActivityRevision,
    /// Such as `4m`: the turn's time while working, otherwise the time in the current state.
    pub elapsed: String,
    pub context_percent: Option<u8>,
    /// The latest tool call, such as `Bash: just test`.
    pub step: Option<String>,
    /// The first linked task.
    pub task: Option<AgentTaskLink>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AgentAnswerChoice {
    pub label: String,
    pub answer: AgentAnswer,
    /// The answer the card suggests, such as Allow once.
    pub suggested: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AgentCardView {
    pub row: AgentRowView,
    /// Such as `Needs permission`.
    pub headline: &'static str,
    /// The pending command, question, message, or error.
    pub detail: String,
    /// Whether the detail is a command, drawn in the terminal font.
    pub detail_is_command: bool,
    pub answers: Vec<AgentAnswerChoice>,
    /// The agent waits on something only its session can answer.
    pub open_to_answer: bool,
    /// Why the last answer failed.
    pub notice: Option<String>,
    /// An answer is in flight.
    pub answering: bool,
}

/// The current time on this machine's clock, which the agents' own clocks share closely enough.
#[must_use]
pub fn current_agent_time() -> AgentTime {
    let micros = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| {
            i64::try_from(elapsed.as_micros()).unwrap_or(i64::MAX)
        });
    AgentTime::from_unix_micros(micros)
}

fn later(time: AgentTime, duration: Duration) -> AgentTime {
    let micros = i64::try_from(duration.as_micros()).unwrap_or(i64::MAX);
    AgentTime::from_unix_micros(time.unix_micros().saturating_add(micros))
}

fn row_view(hosted: HostedAgent<'_>, now: AgentTime) -> AgentRowView {
    let agent = hosted.status;
    AgentRowView {
        key: hosted.key(),
        session: hosted.session(),
        state: match agent.activity {
            AgentActivity::Working => AgentState::Working,
            AgentActivity::Waiting(_) => AgentState::Waiting,
            AgentActivity::Done => AgentState::Done,
            AgentActivity::Errored(_) => AgentState::Errored,
        },
        revision: agent.activity_revision,
        elapsed: elapsed_label(AgentElapsed::between(hosted.since(), now)),
        context_percent: agent.context.map(AgentContextUse::percent),
        step: agent.step.as_ref().map(|step| match &step.summary {
            Some(summary) => format!("{}: {summary}", step.tool),
            None => step.tool.to_string(),
        }),
        task: agent.tasks.first().map(|task| AgentTaskLink {
            id: task.id.clone(),
            title: task
                .summary
                .as_ref()
                .map(|summary| summary.title.to_string()),
        }),
    }
}

fn card_view(
    activity: &AgentActivity,
    row: AgentRowView,
    notice: Option<String>,
    answering: bool,
) -> AgentCardView {
    let choice = |label: &str, answer, suggested| AgentAnswerChoice {
        label: label.to_owned(),
        answer,
        suggested,
    };
    let answers = match activity.answer_choices() {
        Some(AgentAnswerChoices::Permission) => vec![
            choice("Allow once", AgentAnswer::AllowOnce, true),
            choice("Deny", AgentAnswer::Deny, false),
        ],
        Some(AgentAnswerChoices::Options(options)) => (0..)
            .zip(options)
            .map(|(index, option)| choice(option.as_ref(), AgentAnswer::Option(index), false))
            .collect(),
        Some(AgentAnswerChoices::Retry) => vec![choice("Retry turn", AgentAnswer::Retry, true)],
        Some(AgentAnswerChoices::InSession) | None => Vec::new(),
    };
    let (headline, detail, detail_is_command) = match activity {
        AgentActivity::Waiting(AgentPending::Permission(step)) => (
            "Needs permission",
            match &step.summary {
                Some(summary) if step.tool.as_ref() == "Bash" => format!("$ {summary}"),
                Some(summary) => format!("{}: {summary}", step.tool),
                None => step.tool.to_string(),
            },
            true,
        ),
        AgentActivity::Waiting(AgentPending::Questions(questions)) => (
            "Asks",
            questions
                .as_slice()
                .first()
                .map_or_else(String::new, |question| question.text().to_string()),
            false,
        ),
        AgentActivity::Waiting(AgentPending::Input(message)) => {
            ("Needs input", message.to_string(), false)
        }
        AgentActivity::Errored(failure) => (
            "Errored",
            match &failure.message {
                Some(message) => format!("{message} ({})", failure.kind),
                None => failure.kind.to_string(),
            },
            false,
        ),
        AgentActivity::Working | AgentActivity::Done => ("", String::new(), false),
    };
    AgentCardView {
        open_to_answer: answers.is_empty(),
        row,
        headline,
        detail,
        detail_is_command,
        answers,
        notice,
        answering,
    }
}

/// Such as `<1m`, `4m`, `1h 05m`, or `2d 3h`.
fn elapsed_label(elapsed: AgentElapsed) -> String {
    match elapsed {
        AgentElapsed::UnderMinute => "<1m".to_owned(),
        AgentElapsed::Minutes(minutes) => format!("{minutes}m"),
        AgentElapsed::Hours { hours, minutes } => format!("{hours}h {minutes:02}m"),
        AgentElapsed::Days { days, hours } => format!("{days}d {hours}h"),
    }
}

/// Such as `on tower`, `on tower and gus`, or `on tower, gus, and build`.
fn places_label(places: &[&str]) -> String {
    match places {
        [] => String::new(),
        [only] => format!("on {only}"),
        [first, second] => format!("on {first} and {second}"),
        [rest @ .., last] => format!("on {}, and {last}", rest.join(", ")),
    }
}

#[cfg(test)]
mod tests;
