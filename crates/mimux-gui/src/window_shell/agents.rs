//! The Agents sidebar, after the MUX-0268, MUX-0325, and MUX-0330 picks: one list of every
//! Claude Code and Codex agent the window's server knows on this machine and its configured
//! hosts, each a row of one height. The sessions the owner pinned come first, then the agents
//! that need the owner, whose rows offer their answers, then working agents and done agents, each
//! saying how its turn ended. Claude and Codex usage sits at the foot.
//!
//! The panel asks the desktop to answer agents, to open their sessions, and to read their linked
//! tasks through [`AgentRequest`]s, which [`AgentReply`]s answer.

use std::{collections::HashMap, path::PathBuf, time::Duration};

use mimux_models::{
    HostSession, RemoteHost,
    agents::{
        AgentActivity, AgentActivityRevision, AgentAnswer, AgentAnswerChoices, AgentContextUse,
        AgentElapsed, AgentHarness, AgentKey, AgentPending, AgentStatus, AgentTaskId, AgentTime,
        AgentTurnEnding, AgentsOverview, AgentsSnapshot, HostedAgent,
    },
    claude_usage::ClaudeUsageSnapshot,
};
use mimux_wire::agents::AgentAnswerRequest;

use self::usage::UsageView;

pub mod usage;

/// How long a row shows why its answer failed.
const NOTICE_DURATION: Duration = Duration::from_secs(8);
/// The most sessions the owner can pin; pinning another forgets the earliest pin.
pub const PINNED_SESSIONS_MAX: usize = 64;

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

/// What a request was for, so its reply lands on the right row or popover.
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
    usage: ClaudeUsageSnapshot,
    /// Sessions whose agents stay at the top, in the order the owner pinned them.
    pinned: Vec<HostSession>,
    next_request: u64,
    pending: HashMap<AgentRequestId, Pending>,
    notice: Option<Notice>,
    task: Option<AgentTaskPopover>,
}

impl AgentsPanel {
    pub fn observe(&mut self, snapshot: AgentsSnapshot) {
        self.snapshot = snapshot;
    }

    pub fn observe_usage(&mut self, usage: ClaudeUsageSnapshot) {
        self.usage = usage;
    }

    /// Pins `session` to the top while it has an agent, or unpins it; returns whether it is
    /// pinned now.
    pub fn toggle_pin(&mut self, session: HostSession) -> bool {
        if let Some(index) = self.pinned.iter().position(|pinned| *pinned == session) {
            self.pinned.remove(index);
            return false;
        }
        if self.pinned.len() == PINNED_SESSIONS_MAX {
            self.pinned.remove(0);
        }
        self.pinned.push(session);
        true
    }

    /// The pinned sessions, earliest first.
    #[must_use]
    pub fn pinned_sessions(&self) -> &[HostSession] {
        &self.pinned
    }

    /// Restores the pins a previous launch kept, earliest first, keeping the latest ones that fit.
    pub fn restore_pins(&mut self, sessions: impl IntoIterator<Item = HostSession>) {
        self.pinned.clear();
        for session in sessions {
            if !self.pinned.contains(&session) {
                self.pinned.push(session);
            }
        }
        let excess = self.pinned.len().saturating_sub(PINNED_SESSIONS_MAX);
        self.pinned.drain(..excess);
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

    /// Applies a reply; `now` starts a failure notice's display. Returns whether opening a
    /// session failed, which the panel's notice alone says.
    pub fn reply(&mut self, reply: AgentReply, now: AgentTime) -> bool {
        let Some(pending) = self.pending.remove(&reply.id) else {
            return false;
        };
        match (pending, reply.outcome) {
            (Pending::Task(id), outcome) => {
                if let Some(task) = self.task.as_mut().filter(|task| task.id == id) {
                    task.state = match outcome {
                        AgentOutcome::Task(details) => AgentTaskState::Loaded(details),
                        AgentOutcome::Failed(message) => AgentTaskState::Failed(message),
                        AgentOutcome::Done => AgentTaskState::Failed("pwf sent no task".to_owned()),
                    };
                }
                false
            }
            (Pending::Answer(key), AgentOutcome::Failed(message)) => {
                self.notice = Some(Notice {
                    key: Some(key),
                    message,
                    until: later(now, NOTICE_DURATION),
                });
                false
            }
            (Pending::Open, AgentOutcome::Failed(message)) => {
                self.notice = Some(Notice {
                    key: None,
                    message,
                    until: later(now, NOTICE_DURATION),
                });
                true
            }
            (Pending::Answer(_) | Pending::Open, AgentOutcome::Done | AgentOutcome::Task(_)) => {
                false
            }
        }
    }

    fn answering(&self, key: &AgentKey) -> bool {
        self.pending
            .values()
            .any(|pending| matches!(pending, Pending::Answer(answering) if answering == key))
    }

    /// Where `session` stands among the pins, earliest first.
    fn pin_order(&self, session: &HostSession) -> Option<usize> {
        self.pinned.iter().position(|pinned| pinned == session)
    }

    /// `agent`'s row at `now`, with what it asks when it waits or failed.
    fn row(&self, agent: HostedAgent<'_>, now: AgentTime) -> AgentRowView {
        let mut row = row_view(agent, now);
        row.pinned = self.pin_order(&row.session).is_some();
        if !matches!(row.state, AgentState::Waiting | AgentState::Errored) {
            return row;
        }
        let notice = self.notice_for(Some(&row.key), now);
        let ask = ask_view(agent.status, notice, self.answering(&row.key));
        if !ask.detail.is_empty() {
            row.activity.clone_from(&ask.detail);
        }
        row.ask = Some(ask);
        row
    }

    /// What the panel draws at `now`.
    #[must_use]
    pub fn view(
        &self,
        now: AgentTime,
        shown: &mimux_wire::usage_display::AccountsShown,
    ) -> AgentsPanelView {
        let overview = AgentsOverview::new(&self.snapshot);
        let pin_of = |agent: &HostedAgent<'_>| self.pin_order(&agent.session());
        let ordered: Vec<HostedAgent<'_>> = overview
            .needs_owner
            .iter()
            .chain(&overview.working)
            .chain(&overview.done)
            .copied()
            .collect();
        let mut pinned: Vec<(usize, AgentRowView)> = ordered
            .iter()
            .filter_map(|agent| Some((pin_of(agent)?, self.row(*agent, now))))
            .collect();
        pinned.sort_by_key(|(order, _)| *order);
        let rows = ordered
            .iter()
            .filter(|agent| pin_of(agent).is_none())
            .map(|agent| self.row(*agent, now))
            .collect();
        let unreachable = overview
            .unreachable
            .iter()
            .map(|(host, reason)| ((*host).clone(), (*reason).to_owned()))
            .collect();
        AgentsPanelView {
            usage: UsageView::new(&self.usage, now, shown),
            needs_owner: overview.needs_owner.len(),
            pinned: pinned.into_iter().map(|(_, row)| row).collect(),
            rows,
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

    /// The agents that run in `session`, for its tab's mark.
    pub fn session_agents<'a>(
        &'a self,
        session: &'a HostSession,
    ) -> impl Iterator<Item = &'a AgentStatus> {
        self.snapshot.session_agents(session)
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
    pub usage: UsageView,
    pub needs_owner: usize,
    /// The pinned sessions' agents, in the order the owner pinned them.
    pub pinned: Vec<AgentRowView>,
    /// The other agents: waiting ones, oldest first, then failed ones, then working ones, longest
    /// running first, then done ones, most recently done first.
    pub rows: Vec<AgentRowView>,
    /// Hosts whose agents are unknown, and why.
    pub unreachable: Vec<(RemoteHost, String)>,
    /// Why opening a session failed.
    pub notice: Option<String>,
    pub task: Option<AgentTaskPopover>,
}

impl AgentsPanelView {
    #[must_use]
    pub fn total(&self) -> usize {
        self.pinned.len() + self.rows.len()
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AgentState {
    Working,
    Waiting,
    /// No turn runs; the ending is absent until a turn ends after the agent registered.
    Done(Option<AgentTurnEnding>),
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
    /// Such as `4m`: the turn's time while working, otherwise the time in the current state, which
    /// for a done agent reads `4m ago`, or `stopped 4m ago` when its turn was stopped.
    pub elapsed: String,
    pub context_percent: Option<u8>,
    /// What the agent does now, such as `Bash: just test` or what it asks; how its turn ended
    /// once done.
    pub activity: String,
    /// The first linked task.
    pub task: Option<AgentTaskLink>,
    /// Which maker's icon marks the agent.
    pub harness: AgentHarness,
    /// The conversation's title, else the linked task's, else the session's name.
    pub title: String,
    pub pinned: bool,
    /// What a waiting or failed agent asks of the owner.
    pub ask: Option<AgentAskView>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AgentAnswerChoice {
    pub label: String,
    pub answer: AgentAnswer,
    /// The answer the card suggests, such as Allow once.
    pub suggested: bool,
}

/// What a waiting or failed agent asks of the owner, with the answers its row offers.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AgentAskView {
    /// Such as `Permission`.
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
            // Its subagents still work for it.
            AgentActivity::Done(_) if agent.is_delegating() => AgentState::Working,
            AgentActivity::Done(ending) => AgentState::Done(ending),
            AgentActivity::Errored(_) => AgentState::Errored,
        },
        revision: agent.activity_revision,
        elapsed: {
            let elapsed = elapsed_label(AgentElapsed::between(hosted.since(), now));
            match agent.activity {
                AgentActivity::Done(_) if agent.is_delegating() => elapsed,
                AgentActivity::Done(Some(AgentTurnEnding::Aborted)) => {
                    format!("stopped {elapsed} ago")
                }
                AgentActivity::Done(_) => format!("{elapsed} ago"),
                AgentActivity::Working | AgentActivity::Waiting(_) | AgentActivity::Errored(_) => {
                    elapsed
                }
            }
        },
        context_percent: agent.context.map(AgentContextUse::percent),
        activity: activity_line(agent),
        task: agent.tasks.first().map(|task| AgentTaskLink {
            id: task.id.clone(),
            title: task
                .summary
                .as_ref()
                .map(|summary| summary.title.to_string()),
        }),
        harness: agent.harness,
        title: agent
            .title
            .as_ref()
            .map(ToString::to_string)
            .or_else(|| {
                agent
                    .tasks
                    .iter()
                    .find_map(|task| Some(task.summary.as_ref()?.title.to_string()))
            })
            .unwrap_or_else(|| hosted.session().name().to_string()),
        pinned: false,
        ask: None,
    }
}

/// What a row's last line says the agent does; a waiting or failed agent's says what it asks.
fn activity_line(agent: &AgentStatus) -> String {
    if agent.is_delegating() {
        return format!("{} agents running", agent.live_subagents);
    }
    match &agent.activity {
        AgentActivity::Done(Some(AgentTurnEnding::Answered)) => "Finished its turn".to_owned(),
        AgentActivity::Done(Some(AgentTurnEnding::Aborted)) => "Stopped".to_owned(),
        AgentActivity::Done(None) => "Idle".to_owned(),
        AgentActivity::Waiting(_) => "Waiting for you".to_owned(),
        AgentActivity::Errored(failure) => failure.kind.to_string(),
        AgentActivity::Working => match &agent.step {
            Some(step) => match &step.summary {
                Some(summary) => format!("{}: {summary}", step.tool),
                None => step.tool.to_string(),
            },
            None if agent.answering => "Writing".to_owned(),
            None => "Thinking".to_owned(),
        },
    }
}

fn ask_view(agent: &AgentStatus, notice: Option<String>, answering: bool) -> AgentAskView {
    let choice = |label: &str, answer, suggested| AgentAnswerChoice {
        label: label.to_owned(),
        answer,
        suggested,
    };
    let activity = &agent.activity;
    let answers = match agent.answer_choices() {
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
            "Permission",
            match &step.summary {
                Some(summary) if step.tool.as_ref() == "Bash" => format!("$ {summary}"),
                Some(summary) => format!("{}: {summary}", step.tool),
                None => step.tool.to_string(),
            },
            true,
        ),
        AgentActivity::Waiting(AgentPending::Questions(questions)) => (
            "Question",
            questions
                .as_slice()
                .first()
                .map_or_else(String::new, |question| question.text().to_string()),
            false,
        ),
        AgentActivity::Waiting(AgentPending::Input(message)) => {
            ("Input", message.to_string(), false)
        }
        AgentActivity::Errored(failure) => (
            "Failed",
            match &failure.message {
                Some(message) => format!("{message} ({})", failure.kind),
                None => failure.kind.to_string(),
            },
            false,
        ),
        AgentActivity::Working | AgentActivity::Done(_) => ("", String::new(), false),
    };
    AgentAskView {
        open_to_answer: answers.is_empty(),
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

#[cfg(test)]
mod tests;
