//! The Agents sidebar, after the MUX-0340 Lamp pick: every Claude Code and Codex agent the window's
//! server knows on this machine and its configured hosts, in three zones. Agents that need the
//! owner come first and offer their answers, beside the apps' items that wait for the owner, then
//! working agents, then done agents, with the sessions the owner pinned leading their zone. Claude
//! and Codex usage sits at the foot.
//!
//! The panel asks the desktop to answer agents, to open their sessions, to read their linked
//! tasks, and to have an app show an item through [`AgentRequest`]s, which [`AgentReply`]s answer.

use std::{collections::HashMap, path::PathBuf, sync::Arc, time::Duration};

use mimux_models::{
    HostSession, RemoteHost, RemoteHostTime,
    agents::{
        AgentActivity, AgentActivityRevision, AgentAnswer, AgentAnswerChoices, AgentContextUse,
        AgentElapsed, AgentHarness, AgentKey, AgentPending, AgentStatus, AgentTaskId, AgentTime,
        AgentTurnEnding, AgentsOverview, AgentsSnapshot, HostedAgent,
    },
    apps::{AppId, AppLink, AppName, items::AppFeed},
    claude_usage::ClaudeUsageSnapshot,
    project::ProjectAppearance,
};
use mimux_wire::agents::AgentAnswerRequest;

use self::{
    app_items::{AppItemKey, AppItemsFollowed, AppRevealFailure, NeedsYouRow},
    usage::UsageView,
};

pub mod app_items;
pub mod usage;

/// How long a row shows why its answer failed.
const NOTICE_DURATION: Duration = Duration::from_secs(8);
/// The most sessions the owner can pin; pinning another forgets the earliest pin.
pub const PINNED_SESSIONS_MAX: usize = 64;
/// The share of the context window from which a row says how much is used without hovering.
const CONTEXT_PERCENT_WARNING: u8 = 70;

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
    /// Asks the app to show one of its items in its own window.
    Reveal {
        app: AppId,
        link: AppLink,
    },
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
    /// The app did not show the item.
    RevealFailed(AppRevealFailure),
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
    Reveal(AppItemKey),
}

/// Why an agent's last answer, an open, or a reveal failed.
#[derive(Clone, Debug)]
struct Notice {
    target: NoticeTarget,
    message: String,
    until: AgentTime,
}

/// Where a notice shows.
#[derive(Clone, Debug, Eq, PartialEq)]
enum NoticeTarget {
    /// The panel's own line, for an open that failed.
    Panel,
    Agent(AgentKey),
    Item(AppItemKey),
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
    app_items: AppItemsFollowed,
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

    pub(super) fn remote_agents(&self) -> &[mimux_models::agents::RemoteHostAgents] {
        &self.snapshot.remote_hosts
    }

    pub fn observe_usage(&mut self, usage: ClaudeUsageSnapshot) {
        self.usage = usage;
    }

    /// Takes each configured app's items, in configuration order.
    pub fn observe_app_items(&mut self, feeds: Vec<Arc<AppFeed>>) {
        self.app_items.observe(feeds);
    }

    pub fn observe_app_names(&mut self, names: Vec<(AppId, AppName)>) {
        self.app_items.observe_names(names);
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
        self.clear_notice(&NoticeTarget::Agent(key.clone()));
        let request = AgentAnswerRequest {
            host: key.host.clone(),
            thread: key.thread.clone(),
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

    /// Asks the app to show the item at `link` in its own window.
    pub fn reveal(&mut self, item: &AppItemKey, link: AppLink) -> AgentRequest {
        self.request(
            Pending::Reveal(item.clone()),
            AgentRequestKind::Reveal {
                app: item.app.clone(),
                link,
            },
        )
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
    /// session failed, which the panel's notice alone says; a failed reveal says why on its
    /// item's row.
    pub fn reply(&mut self, reply: AgentReply, now: AgentTime) -> bool {
        let Some(pending) = self.pending.remove(&reply.id) else {
            return false;
        };
        match (pending, reply.outcome) {
            (Pending::Task(id), outcome) => {
                if let Some(task) = self.task.as_mut().filter(|task| task.id == id) {
                    task.state = task_state(outcome);
                }
                false
            }
            (Pending::Answer(key), AgentOutcome::Failed(message)) => {
                self.show_notice(NoticeTarget::Agent(key), message, now);
                false
            }
            (Pending::Open, AgentOutcome::Failed(message)) => {
                self.show_notice(NoticeTarget::Panel, message, now);
                true
            }
            (Pending::Reveal(item), AgentOutcome::RevealFailed(failure)) => {
                let message = failure.message(&self.app_items.name(&item.app));
                self.show_notice(NoticeTarget::Item(item), message, now);
                false
            }
            (Pending::Reveal(item), AgentOutcome::Failed(message)) => {
                self.show_notice(NoticeTarget::Item(item), message, now);
                false
            }
            (Pending::Reveal(item), AgentOutcome::Done | AgentOutcome::Task(_)) => {
                self.clear_notice(&NoticeTarget::Item(item));
                false
            }
            (
                Pending::Answer(_) | Pending::Open,
                AgentOutcome::Done | AgentOutcome::Task(_) | AgentOutcome::RevealFailed(_),
            ) => false,
        }
    }

    /// Drops the notice at `target`, leaving one elsewhere.
    fn clear_notice(&mut self, target: &NoticeTarget) {
        if self
            .notice
            .as_ref()
            .is_some_and(|notice| notice.target == *target)
        {
            self.notice = None;
        }
    }

    fn show_notice(&mut self, target: NoticeTarget, message: String, now: AgentTime) {
        self.notice = Some(Notice {
            target,
            message,
            until: later(now, NOTICE_DURATION),
        });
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
        let notice = self.notice_for(&NoticeTarget::Agent(row.key.clone()), now);
        let ask = ask_view(agent.status, notice, self.answering(&row.key));
        if !ask.detail.is_empty() {
            row.activity.clone_from(&ask.detail);
        }
        row.ask = Some(ask);
        row
    }

    /// `agents`' rows at `now`, in their order with the pinned sessions' leading as they were
    /// pinned.
    fn zone(&self, agents: &[HostedAgent<'_>], now: AgentTime) -> Vec<AgentRowView> {
        let mut rows: Vec<AgentRowView> =
            agents.iter().map(|agent| self.row(*agent, now)).collect();
        rows.sort_by_key(|row| self.pin_order(&row.session).unwrap_or(usize::MAX));
        rows
    }

    /// What the panel draws at `now`.
    #[must_use]
    pub fn view(
        &self,
        now: AgentTime,
        usage_choices: &mimux_wire::usage_display::UsageDisplayChoices,
    ) -> AgentsPanelView {
        let overview = AgentsOverview::new(&self.snapshot);
        let mut needing_owner = self.zone(&overview.needs_owner, now);
        let mut working = self.zone(&overview.working, now);
        let mut done = self.zone(&overview.done, now);
        let usual = usual_harness(needing_owner.iter().chain(&working).chain(&done));
        for row in needing_owner
            .iter_mut()
            .chain(&mut working)
            .chain(&mut done)
        {
            row.shows_maker = row.harness != usual;
        }
        let since = |row: &AgentRowView| {
            overview
                .needs_owner
                .iter()
                .find(|agent| agent.key() == row.key)
                .map_or(now, |agent| agent.since())
        };
        let mut items = self.app_items.rows(now);
        if let Some(Notice {
            target: NoticeTarget::Item(key),
            message,
            until,
        }) = &self.notice
            && *until > now
        {
            for item in items.iter_mut().filter(|item| item.key == *key) {
                item.notice = Some(message.clone());
            }
        }
        let needing_owner = app_items::merge_needs_you(needing_owner, since, items);
        let now_remote = RemoteHostTime::from_unix_millis(now.unix_micros().div_euclid(1000));
        let unreachable = self
            .snapshot
            .remote_hosts
            .iter()
            .filter(|state| state.connection.disconnected_recently(now_remote))
            .map(|state| (state.host.clone(), "Reconnecting…".to_owned()))
            .collect();
        AgentsPanelView {
            usage: UsageView::new(&self.usage, now, usage_choices),
            needing_owner,
            working,
            done,
            unreachable,
            notice: self.notice_for(&NoticeTarget::Panel, now),
            task: self.task.clone(),
        }
    }

    /// The failure shown at `now` at `target`.
    fn notice_for(&self, target: &NoticeTarget, now: AgentTime) -> Option<String> {
        self.notice
            .as_ref()
            .filter(|notice| notice.until > now && notice.target == *target)
            .map(|notice| notice.message.clone())
    }

    /// The agents that run in `session`, for its tab's mark.
    pub fn session_agents<'a>(
        &'a self,
        session: &'a HostSession,
    ) -> impl Iterator<Item = &'a AgentStatus> {
        self.snapshot.session_agents(session)
    }

    /// How many agents wait on the owner or failed, and apps' items wait for the owner, for the
    /// header's count.
    #[must_use]
    pub fn needs_owner(&self) -> usize {
        let agents = self
            .snapshot
            .hosted_agents()
            .filter(|agent| agent.status.activity.needs_owner())
            .count();
        agents + self.app_items.needs_owner()
    }
}

/// What the panel draws.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct AgentsPanelView {
    pub usage: UsageView,
    /// Waiting agents and apps' waiting items, oldest first, then failed agents. In each zone the
    /// pins lead.
    pub needing_owner: Vec<NeedsYouRow>,
    /// Longest running first.
    pub working: Vec<AgentRowView>,
    /// Most recently done first.
    pub done: Vec<AgentRowView>,
    /// Brief notices for hosts that disconnected after reporting successfully.
    pub unreachable: Vec<(RemoteHost, String)>,
    /// Why opening a session failed.
    pub notice: Option<String>,
    pub task: Option<AgentTaskPopover>,
}

impl AgentsPanelView {
    #[must_use]
    pub fn total(&self) -> usize {
        self.needing_owner.len() + self.working.len() + self.done.len()
    }

    /// Every agent's row, from the most urgent zone to the least.
    pub fn rows(&self) -> impl Iterator<Item = &AgentRowView> {
        self.needing_owner
            .iter()
            .filter_map(NeedsYouRow::agent)
            .chain(&self.working)
            .chain(&self.done)
    }

    /// Every agent's row, as [`Self::rows`] orders them.
    pub fn rows_mut(&mut self) -> impl Iterator<Item = &mut AgentRowView> {
        self.needing_owner
            .iter_mut()
            .filter_map(NeedsYouRow::agent_mut)
            .chain(&mut self.working)
            .chain(&mut self.done)
    }

    /// Every waiting item's row, in the needs-you zone's order.
    pub fn items(&self) -> impl Iterator<Item = &app_items::AppItemRowView> {
        self.needing_owner.iter().filter_map(NeedsYouRow::item)
    }

    /// Every waiting item's row, as [`Self::items`] orders them.
    pub fn items_mut(&mut self) -> impl Iterator<Item = &mut app_items::AppItemRowView> {
        self.needing_owner
            .iter_mut()
            .filter_map(NeedsYouRow::item_mut)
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
    /// Whether the agent's maker differs from most agents', so its mark says something.
    pub shows_maker: bool,
    /// The conversation's title, else the linked task's, else the session's name.
    pub title: String,
    pub pinned: bool,
    /// What a waiting or failed agent asks of the owner.
    pub ask: Option<AgentAskView>,
    /// The icon and color of the project that owns the session, as its tab draws them; the
    /// default appearance when no project does.
    pub project: ProjectAppearance,
}

impl AgentRowView {
    /// The context share, once it is high enough that the row says so without hovering.
    #[must_use]
    pub fn context_percent_warning(&self) -> Option<u8> {
        self.context_percent
            .filter(|percent| *percent >= CONTEXT_PERCENT_WARNING)
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AgentAnswerChoice {
    pub label: String,
    pub answer: AgentAnswer,
    /// The answer the row suggests, such as Allow once.
    pub suggested: bool,
}

/// What a waiting or failed agent asks of the owner, with the answers its row offers.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AgentAskView {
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

/// What a task's popover shows once its read answered with `outcome`.
fn task_state(outcome: AgentOutcome) -> AgentTaskState {
    match outcome {
        AgentOutcome::Task(details) => AgentTaskState::Loaded(details),
        AgentOutcome::Failed(message) => AgentTaskState::Failed(message),
        AgentOutcome::Done | AgentOutcome::RevealFailed(_) => {
            AgentTaskState::Failed("pwf sent no task".to_owned())
        }
    }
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
        harness: agent.thread.harness,
        shows_maker: false,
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
        project: ProjectAppearance::default(),
    }
}

/// The maker most of `rows` share, whose mark would only repeat itself; Claude Code on a tie.
fn usual_harness<'a>(rows: impl Iterator<Item = &'a AgentRowView>) -> AgentHarness {
    let (mut codex, mut total) = (0_usize, 0_usize);
    for row in rows {
        total += 1;
        if row.harness == AgentHarness::Codex {
            codex += 1;
        }
    }
    if codex * 2 > total {
        AgentHarness::Codex
    } else {
        AgentHarness::ClaudeCode
    }
}

/// What a row's last line says the agent does; a waiting or failed agent's says what it asks.
fn activity_line(agent: &AgentStatus) -> String {
    if agent.is_delegating() {
        return match agent.live_subagents {
            1 => "1 agent running".to_owned(),
            running => format!("{running} agents running"),
        };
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
    let (detail, detail_is_command) = match activity {
        AgentActivity::Waiting(AgentPending::Permission(step)) => (
            match &step.summary {
                Some(summary) if step.tool.as_ref() == "Bash" => summary.to_string(),
                Some(summary) => format!("{}: {summary}", step.tool),
                None => step.tool.to_string(),
            },
            true,
        ),
        AgentActivity::Waiting(AgentPending::Questions(questions)) => (
            questions
                .as_slice()
                .first()
                .map_or_else(String::new, |question| question.text().to_string()),
            false,
        ),
        AgentActivity::Waiting(AgentPending::Input(message)) => (message.to_string(), false),
        AgentActivity::Errored(failure) => (
            match &failure.message {
                Some(message) => format!("{message} ({})", failure.kind),
                None => failure.kind.to_string(),
            },
            false,
        ),
        AgentActivity::Working | AgentActivity::Done(_) => (String::new(), false),
    };
    AgentAskView {
        open_to_answer: answers.is_empty(),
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
