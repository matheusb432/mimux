//! Each thread's row: what it says from its live agent or its listing, and which of its lines each
//! row mode shows.

use mimux_models::{
    HostSession,
    agents::{
        AgentActivity, AgentContextUse, AgentElapsed, AgentKey, AgentStatus, AgentSubagentType,
        AgentThread, AgentThreadEndReason, AgentThreadListing, AgentTime, AgentTurnEnding,
        AgentTurnQuestion, AgentTurnQuestions, HostedAgent, thread_zones,
    },
    project::ProjectAppearance,
};
use mimux_wire::usage_display::SidebarAgentRows;

use super::{
    AgentLinkedTask, AgentRowFreshness, AgentRowQuestion, AgentRowQuestionKind, AgentRowSubagents,
    AgentRowView, AgentState, AgentZone, elapsed_label,
};

/// Where a row shows its title.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AgentRowTitle {
    /// Only in the session's tooltip.
    Hidden,
    /// Beside the session, on the row's only line.
    Inline,
    /// On a line of its own.
    Below,
}

/// What a row shows beyond its first line in a row mode, and which of its actions it shows.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AgentRowLines<'a> {
    pub title: AgentRowTitle,
    /// What the agent does now, or how its thread ended; never empty.
    pub activity: Option<&'a str>,
    /// The first linked task, shown as context.
    pub task: Option<AgentRowTask<'a>>,
    /// The quiet ✓ that closes the thread.
    pub close_button: bool,
    /// The questions its agent's finished turn asks, highlighted below its other lines.
    pub questions: &'a [AgentRowQuestion],
}

/// A row's first task, at the end of one of the row's lines.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AgentRowTask<'a> {
    pub task: &'a AgentLinkedTask,
    pub line: AgentTaskLine,
}

/// The line a row's task ends: the last line of text the row shows below its first.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AgentTaskLine {
    Title,
    Activity,
}

impl AgentTaskLine {
    /// The last line below the first of a row that shows its title as `title` and `activity`;
    /// `None` when the row shows neither below its first line.
    const fn last(title: AgentRowTitle, activity: Option<&str>) -> Option<Self> {
        match (title, activity) {
            (_, Some(_)) => Some(Self::Activity),
            (AgentRowTitle::Below, None) => Some(Self::Title),
            (AgentRowTitle::Hidden | AgentRowTitle::Inline, None) => None,
        }
    }
}

/// How a row's time reads at a glance: tinted with its state, or plain where nothing runs or waits.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AgentElapsedTone {
    Working,
    Waiting,
    Errored,
    /// The turn finished, so the time says how long ago.
    Done,
    /// Closed, stopped, or ended.
    Plain,
}

/// How a row's menu reviews its thread.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AgentReviewAction {
    Close,
    Reopen,
}

impl AgentRowView {
    #[must_use]
    pub const fn elapsed_tone(&self) -> AgentElapsedTone {
        match (self.zone, self.state) {
            (AgentZone::Closed, _)
            | (_, AgentState::Done(Some(AgentTurnEnding::Aborted)) | AgentState::Ended(_)) => {
                AgentElapsedTone::Plain
            }
            (_, AgentState::Working) => AgentElapsedTone::Working,
            (_, AgentState::Waiting) => AgentElapsedTone::Waiting,
            (_, AgentState::Errored) => AgentElapsedTone::Errored,
            (_, AgentState::Done(_)) => AgentElapsedTone::Done,
        }
    }

    /// How the row's menu reviews its thread: a thread to review or a failed one closes, and a
    /// closed one reopens.
    #[must_use]
    pub fn review_action(&self) -> Option<AgentReviewAction> {
        match (self.zone, self.state) {
            (AgentZone::ToReview, _) | (AgentZone::NeedsYou, AgentState::Errored) => {
                Some(AgentReviewAction::Close)
            }
            (AgentZone::Closed, _) => Some(AgentReviewAction::Reopen),
            (AgentZone::NeedsYou | AgentZone::Working, _) => None,
        }
    }

    /// What the row shows in `mode`: Compact rows are calm, while Detailed rows always show what
    /// the agent does and its task, and how a thread to review ended. A card that needs the owner
    /// shows what it asks instead; closed rows keep to one dim line.
    #[must_use]
    pub fn lines(&self, mode: SidebarAgentRows) -> AgentRowLines<'_> {
        let detailed = mode == SidebarAgentRows::Detailed;
        let activity = Some(self.activity.as_str()).filter(|activity| !activity.is_empty());
        let (title, activity, close_button) = match (self.zone, detailed) {
            (AgentZone::NeedsYou, _) => (AgentRowTitle::Hidden, None, false),
            (AgentZone::Working, true) => (AgentRowTitle::Below, activity, false),
            (AgentZone::Working, false) => (AgentRowTitle::Below, None, false),
            (AgentZone::ToReview, true) => (AgentRowTitle::Below, activity, true),
            (AgentZone::ToReview, false) => (AgentRowTitle::Inline, None, true),
            (AgentZone::Closed, _) => (AgentRowTitle::Inline, None, false),
        };
        let shows_task = detailed && matches!(self.zone, AgentZone::Working | AgentZone::ToReview);
        let task = self.task.as_ref().filter(|_| shows_task).and_then(|task| {
            Some(AgentRowTask {
                task,
                line: AgentTaskLine::last(title, activity)?,
            })
        });
        // A closed thread's owner has dealt with its turn.
        let questions = match self.zone {
            AgentZone::ToReview | AgentZone::Working => self.questions.as_slice(),
            AgentZone::NeedsYou | AgentZone::Closed => &[],
        };
        AgentRowLines {
            title,
            activity,
            task,
            close_button,
            questions,
        }
    }
}

/// The live `hosted` agent's row in `zone` at `now`.
pub(super) fn live_row(hosted: HostedAgent<'_>, zone: AgentZone, now: AgentTime) -> AgentRowView {
    let agent = hosted.status;
    let delegating = agent.is_delegating();
    let state = match &agent.activity {
        AgentActivity::Working => AgentState::Working,
        AgentActivity::Waiting(_) => AgentState::Waiting,
        // Its subagents still work for it.
        AgentActivity::Done(_) if delegating => AgentState::Working,
        AgentActivity::Done(ending) => AgentState::Done(*ending),
        AgentActivity::Errored(_) => AgentState::Errored,
    };
    // A delegating agent's turn runs on in its subagents, so its time counts from the turn's start.
    let since = if delegating {
        thread_zones::turn_since(agent)
    } else {
        hosted.since()
    };
    let subagent_types = || agent.live_subagent_types.iter();
    AgentRowView {
        key: hosted.key(),
        session: hosted.session(),
        zone,
        state,
        revision: agent.activity_revision,
        elapsed: elapsed(state, since, now),
        context_percent: agent.context.map(AgentContextUse::percent),
        activity: match agent.silent_since {
            Some(heard_at) => format!(
                "Silent: nothing reported for {}",
                elapsed_label(AgentElapsed::between(heard_at, now))
            ),
            None if delegating => delegating_line(agent.live_subagents, subagent_types()),
            None => activity_line(agent),
        },
        task: agent.tasks.first().map(|task| AgentLinkedTask {
            id: task.id.clone(),
            title: task
                .summary
                .as_ref()
                .map(|summary| summary.title.to_string()),
        }),
        harness: agent.thread.harness,
        title: live_title(hosted),
        pinned: false,
        reviewing: false,
        ask: None,
        resumable: false,
        working_directory: None,
        freshness: AgentRowFreshness::Current,
        notice: None,
        project: ProjectAppearance::default(),
        subagents: running_subagents(agent.live_subagents, subagent_types()),
        questions: agent
            .turn_questions
            .iter()
            .flat_map(AgentTurnQuestions::as_slice)
            .map(row_question)
            .collect(),
    }
}

fn row_question(question: &AgentTurnQuestion) -> AgentRowQuestion {
    let kind = match question {
        AgentTurnQuestion::Confirmation(_) => AgentRowQuestionKind::Confirmation,
        AgentTurnQuestion::Choice { .. } => AgentRowQuestionKind::Choice,
        AgentTurnQuestion::Open(_) => AgentRowQuestionKind::Open,
    };
    AgentRowQuestion {
        kind,
        text: question.text().to_string(),
        options: question.options().iter().map(ToString::to_string).collect(),
    }
}

/// The conversation's title, else its first summarized task's, else the session's name.
pub(super) fn live_title(hosted: HostedAgent<'_>) -> String {
    let agent = hosted.status;
    agent
        .title
        .as_ref()
        .map(ToString::to_string)
        .or_else(|| {
            agent
                .tasks
                .iter()
                .find_map(|task| Some(task.summary.as_ref()?.title.to_string()))
        })
        .unwrap_or_else(|| hosted.session().name().to_string())
}

/// The row of `listing`, whose thread no live agent runs, in `zone` at `now`; `None` without a
/// session to name it by.
pub(super) fn listing_row(
    listing: &AgentThreadListing,
    key: AgentKey,
    zone: AgentZone,
    now: AgentTime,
) -> Option<AgentRowView> {
    let thread = &listing.thread;
    let name = thread.session.clone()?;
    let session = match &key.host {
        Some(host) => HostSession::remote(host.clone(), name),
        None => HostSession::local(name),
    };
    let delegating = matches!(thread.activity, AgentActivity::Done(_))
        && !thread.subagents.live().is_empty()
        && thread.ended.is_none();
    let state = match (&thread.activity, thread.ended) {
        (_, Some(end)) => AgentState::Ended(end.reason),
        (AgentActivity::Working | AgentActivity::Waiting(_), None) => AgentState::Working,
        (AgentActivity::Done(_), None) if delegating => AgentState::Working,
        (AgentActivity::Done(ending), None) => AgentState::Done(*ending),
        (AgentActivity::Errored(_), None) => AgentState::Errored,
    };
    let since = match (state, thread.ended) {
        (_, Some(end)) => end.at,
        (AgentState::Working, None) => thread.turn_started_at.unwrap_or(thread.activity_changed_at),
        _ => thread.activity_changed_at,
    };
    let activity = match (thread.ended, &thread.activity) {
        (Some(end), _) => ending_line(&thread.activity, Some(end.reason)),
        (None, AgentActivity::Done(_)) if delegating => {
            let count = u32::try_from(thread.subagents.live().len()).unwrap_or(u32::MAX);
            delegating_line(count, thread.subagents.live_types())
        }
        (None, AgentActivity::Working) => "Working".to_owned(),
        (None, AgentActivity::Waiting(_)) => "Waiting for you".to_owned(),
        (None, activity) => ending_line(activity, None),
    };
    Some(AgentRowView {
        key,
        session,
        zone,
        state,
        revision: thread.version.activity_revision,
        elapsed: elapsed(state, since, now),
        context_percent: thread.context.map(AgentContextUse::percent),
        activity,
        task: thread.tasks.as_slice().first().map(|id| AgentLinkedTask {
            id: id.clone(),
            title: None,
        }),
        harness: thread.key.harness,
        title: listing_title(thread),
        pinned: false,
        reviewing: false,
        ask: None,
        resumable: false,
        working_directory: None,
        freshness: if listing.stale {
            AgentRowFreshness::Stale
        } else {
            AgentRowFreshness::Current
        },
        notice: None,
        project: ProjectAppearance::default(),
        subagents: match thread.ended {
            Some(_) => None,
            None => running_subagents(
                u32::try_from(thread.subagents.live().len()).unwrap_or(u32::MAX),
                thread.subagents.live_types(),
            ),
        },
        questions: Vec::new(),
    })
}

fn listing_title(thread: &AgentThread) -> String {
    thread
        .title
        .as_ref()
        .map(ToString::to_string)
        .or_else(|| thread.session.as_ref().map(ToString::to_string))
        .unwrap_or_else(|| thread.key.conversation.to_string())
}

/// Such as `4m`: the turn's time while working, otherwise the time in the current state, which
/// for a done agent reads `4m ago`, `stopped 4m ago` when its turn was stopped, or `ended 4m ago`.
fn elapsed(state: AgentState, since: AgentTime, now: AgentTime) -> String {
    let elapsed = elapsed_label(AgentElapsed::between(since, now));
    match state {
        AgentState::Done(Some(AgentTurnEnding::Aborted)) => format!("stopped {elapsed} ago"),
        AgentState::Done(_) => format!("{elapsed} ago"),
        AgentState::Ended(_) => format!("ended {elapsed} ago"),
        AgentState::Working | AgentState::Waiting | AgentState::Errored => elapsed,
    }
}

/// A closed row's time: how long ago it closed.
pub(super) fn closed_elapsed(at: AgentTime, now: AgentTime) -> String {
    format!("{} ago", elapsed_label(AgentElapsed::between(at, now)))
}

/// The `count` subagents running for an agent, of `types`; `None` when none runs.
fn running_subagents<'a>(
    count: u32,
    types: impl Iterator<Item = &'a AgentSubagentType>,
) -> Option<AgentRowSubagents> {
    let count = std::num::NonZeroU32::new(count)?;
    Some(AgentRowSubagents {
        count,
        summary: delegating_line(count.get(), types),
    })
}

/// Such as `2 agents running · general-purpose, Explore`: how many subagents work for a delegating
/// agent, and each type their hooks named once.
fn delegating_line<'a>(count: u32, types: impl Iterator<Item = &'a AgentSubagentType>) -> String {
    let mut named: Vec<&str> = Vec::new();
    for agent_type in types {
        if !named.contains(&agent_type.as_ref()) {
            named.push(agent_type.as_ref());
        }
    }
    let running = match count {
        1 => "1 agent running".to_owned(),
        running => format!("{running} agents running"),
    };
    if named.is_empty() {
        running
    } else {
        format!("{running} · {}", named.join(", "))
    }
}

/// What a live agent does now, or how its turn ended; a waiting or failed agent's says what it
/// asks until its ask replaces it.
fn activity_line(agent: &AgentStatus) -> String {
    match &agent.activity {
        AgentActivity::Waiting(_) => "Waiting for you".to_owned(),
        AgentActivity::Working => match &agent.step {
            Some(step) => step
                .code_mode_line()
                .unwrap_or_else(|| match &step.summary {
                    Some(summary) => format!("{}: {summary}", step.tool),
                    None => step.tool.to_string(),
                }),
            None if agent.answering => "Writing".to_owned(),
            None => "Thinking".to_owned(),
        },
        activity @ (AgentActivity::Done(_) | AgentActivity::Errored(_)) => {
            ending_line(activity, None)
        }
    }
}

/// How a thread to review ended: why it ended, else how its last turn did.
fn ending_line(activity: &AgentActivity, ended: Option<AgentThreadEndReason>) -> String {
    if let Some(reason) = ended {
        return match reason {
            AgentThreadEndReason::SessionEnd => "Session ended",
            AgentThreadEndReason::Clear => "Cleared",
            AgentThreadEndReason::PaneClosed => "Pane closed",
            AgentThreadEndReason::ShellReturned => "Shell returned",
            AgentThreadEndReason::ProcessGone => "Process gone",
            AgentThreadEndReason::Replaced => "Replaced in its pane",
        }
        .to_owned();
    }
    match activity {
        AgentActivity::Done(Some(AgentTurnEnding::Answered)) => "Finished its turn".to_owned(),
        AgentActivity::Done(Some(AgentTurnEnding::Aborted)) => "Stopped".to_owned(),
        AgentActivity::Done(None) => "Idle".to_owned(),
        AgentActivity::Errored(failure) => match &failure.message {
            Some(message) => format!("Failed: {message} ({})", failure.kind),
            None => format!("Failed: {}", failure.kind),
        },
        AgentActivity::Working => "Working".to_owned(),
        AgentActivity::Waiting(_) => "Waiting for you".to_owned(),
    }
}
