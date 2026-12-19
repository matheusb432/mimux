//! What the panel draws: its zones' rows built from the live agents and the thread history, what a
//! waiting or failed agent asks, the unreachable hosts, and the usage at its foot.

use std::collections::HashSet;

use mimux_models::{
    HostSession, ProjectPath, RemoteHost, RemoteHostTime,
    agents::{
        AgentActivity, AgentActivityRevision, AgentAnswer, AgentAnswerChoices, AgentHarness,
        AgentKey, AgentPending, AgentStatus, AgentTaskId, AgentThreadEndReason, AgentTime,
        AgentTurnEnding, HostedAgent,
        thread_zones::{ClosedThread, LocalReview, ThreadZones, ZonedThread},
    },
    project::ProjectAppearance,
};

use super::{
    AgentResumePromptView, AgentsPanel, ClosedSearchView,
    app_items::{self, NeedsYouRow},
    notices::NoticeTarget,
    rows,
    usage::UsageView,
};

impl AgentsPanel {
    /// The folder the thread at `key` last reported working in, by its listing.
    fn thread_working_directory(&self, key: &AgentKey) -> Option<ProjectPath> {
        let listing = self.listing(&key.thread)?;
        let directory = listing.thread.working_directory.as_ref()?;
        ProjectPath::try_new(directory.as_ref().into()).ok()
    }

    /// `agent`'s row in the needs-you zone at `now`, with what it asks.
    fn needs_row(&self, agent: HostedAgent<'_>, now: AgentTime) -> AgentRowView {
        let mut row = rows::live_row(agent, AgentZone::NeedsYou, now);
        row.pinned = self.pin_order(&row.session).is_some();
        row.working_directory = self.thread_working_directory(&row.key);
        row.reviewing = self.reviewing(&row.key);
        let notice = self.notice_for(&NoticeTarget::Agent(row.key.clone()), now);
        let ask = ask_view(agent.status, notice, self.answering(&row.key));
        if !ask.detail.is_empty() {
            row.activity.clone_from(&ask.detail);
        }
        row.ask = Some(ask);
        row
    }

    /// `thread`'s row in `zone` at `now`, which offers Resume when its thread ended and did not
    /// resume lately, whether or not its last session still runs, since a thread's end means its
    /// agent left that session; `None` without a session to name it by.
    fn thread_row(
        &self,
        thread: &ZonedThread<'_>,
        zone: AgentZone,
        now: AgentTime,
    ) -> Option<AgentRowView> {
        let mut row = match thread {
            ZonedThread::Live(agent) => rows::live_row(*agent, zone, now),
            ZonedThread::Listed { listing, key } => {
                let mut row = rows::listing_row(listing, key.clone(), zone, now)?;
                let resumable_thread = listing.thread.ended.is_some()
                    && listing.thread.working_directory.is_some()
                    && row.freshness == AgentRowFreshness::Current;
                if let Some(session) = self.resumed_in(&key.thread, now) {
                    row.activity = format!("Resumed in {session}");
                } else {
                    row.resumable =
                        matches!(zone, AgentZone::ToReview | AgentZone::Closed) && resumable_thread;
                }
                row
            }
        };
        row.pinned = self.pin_order(&row.session).is_some();
        row.working_directory = self.thread_working_directory(&row.key);
        row.reviewing = self.reviewing(&row.key);
        row.notice = self.notice_for(&NoticeTarget::Agent(row.key.clone()), now);
        Some(row)
    }

    /// `rows` with the pinned sessions' leading as they were pinned.
    fn lead_with_pins(&self, mut rows: Vec<AgentRowView>) -> Vec<AgentRowView> {
        rows.sort_by_key(|row| self.pin_order(&row.session).unwrap_or(usize::MAX));
        rows
    }

    fn needs_you_agents(
        &self,
        zones: &ThreadZones<'_>,
        now: AgentTime,
    ) -> Vec<(AgentRowView, AgentTime)> {
        let mut needing_owner: Vec<_> = zones
            .needs_owner
            .iter()
            .map(|agent| (self.needs_row(*agent, now), agent.since()))
            .collect();
        needing_owner.sort_by_key(|(row, _)| self.pin_order(&row.session).unwrap_or(usize::MAX));
        needing_owner
    }

    /// Inbox agents followed by live, unclosed turns that finished with questions.
    pub(super) fn attention_rows(&self) -> Vec<(AgentRowView, AgentTime)> {
        let now = super::current_agent_time();
        let reviews = self.projected_reviews();
        let zones = ThreadZones::new(&self.snapshot, self.threads.as_ref(), &reviews);
        let mut agents = self.needs_you_agents(&zones, now);
        let first_review = agents.len();
        agents.extend(zones.to_review.into_iter().filter_map(|thread| {
            let ZonedThread::Live(agent) = thread else {
                return None;
            };
            if !agent.status.is_finished() || agent.status.turn_questions.is_none() {
                return None;
            }
            let row = rows::live_row(agent, AgentZone::ToReview, now);
            Some((row, agent.since()))
        }));
        agents[first_review..]
            .sort_by_key(|(row, _)| self.pin_order(&row.session).unwrap_or(usize::MAX));
        agents
    }

    /// The needs-you zone's rows among `zones` at `now`: waiting agents and apps' waiting items,
    /// oldest first, then failed agents, the pins leading.
    fn needs_you_rows(&self, zones: &ThreadZones<'_>, now: AgentTime) -> Vec<NeedsYouRow> {
        let needing_owner = self.needs_you_agents(zones, now);
        let mut items = self.app_items.rows(now);
        for item in &mut items {
            item.notice = self.notice_for(&NoticeTarget::Item(item.key.clone()), now);
        }
        app_items::merge_needs_you(needing_owner, items)
    }

    /// The needs-you zone's rows at `now`, as the panel orders them.
    #[must_use]
    pub fn needs_you(&self, now: AgentTime) -> Vec<NeedsYouRow> {
        let reviews = self.projected_reviews();
        let zones = ThreadZones::new(&self.snapshot, self.threads.as_ref(), &reviews);
        self.needs_you_rows(&zones, now)
    }

    /// What the panel draws at `now`.
    #[must_use]
    pub fn view(
        &self,
        now: AgentTime,
        usage_choices: &mimux_wire::usage_display::UsageDisplayChoices,
    ) -> AgentsPanelView {
        let reviews = self.projected_reviews();
        let zones = ThreadZones::new(&self.snapshot, self.threads.as_ref(), &reviews);
        self.thread_counts.get_or_init(|| zones.counts());
        let needing_owner = self.needs_you_rows(&zones, now);
        let thread_rows = |threads: &[ZonedThread<'_>], zone| {
            threads
                .iter()
                .filter_map(|thread| self.thread_row(thread, zone, now))
                .collect::<Vec<_>>()
        };
        let to_review = self.lead_with_pins(thread_rows(&zones.to_review, AgentZone::ToReview));
        let working = self.lead_with_pins(thread_rows(&zones.working, AgentZone::Working));
        let closed_row = |closed: &ClosedThread<'_>| {
            let mut row = self.thread_row(&closed.thread, AgentZone::Closed, now)?;
            row.elapsed = rows::closed_elapsed(closed.at, now);
            Some(row)
        };
        let (closed, closed_search) = match &self.closed_search {
            None => (zones.closed.iter().filter_map(closed_row).collect(), None),
            Some(search) => {
                // A thread reopened since the search read it shows in its new zone instead.
                let shown: HashSet<&AgentKey> = needing_owner
                    .iter()
                    .filter_map(NeedsYouRow::agent)
                    .chain(&to_review)
                    .chain(&working)
                    .map(|row| &row.key)
                    .collect();
                let found: Vec<AgentRowView> = search
                    .found
                    .iter()
                    .filter(|listing| {
                        reviews.get(&listing.thread.key) != Some(LocalReview::Reopened)
                    })
                    .filter_map(|listing| ClosedThread::found(listing, self.threads.as_ref()))
                    .filter_map(|closed| closed_row(&closed))
                    .filter(|row| !shown.contains(&row.key))
                    .collect();
                let view = search.view(found.len());
                (found, Some(view))
            }
        };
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
            to_review,
            working,
            closed,
            closed_open: self.closed_open,
            closed_search,
            unreachable,
            notice: self.notice_for(&NoticeTarget::Panel, now),
            resume: self.resume_prompt(),
            agent_rows: usage_choices.agent_rows,
            subagent_mark: usage_choices.subagent_mark,
        }
    }
}

/// What the panel draws.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct AgentsPanelView {
    pub usage: UsageView,
    /// Waiting agents and apps' waiting items, oldest first, then failed agents. In each zone the
    /// pins lead.
    pub needing_owner: Vec<NeedsYouRow>,
    /// Done or ended threads not closed yet, most recently first.
    pub to_review: Vec<AgentRowView>,
    /// Longest running first, then the last known running threads of hosts not connected now.
    pub working: Vec<AgentRowView>,
    /// The newest closed threads, most recently closed first.
    pub closed: Vec<AgentRowView>,
    /// Whether the Closed list shows its rows.
    pub closed_open: bool,
    /// What the Closed list's search found, whose rows `closed` holds in place of the newest.
    pub closed_search: Option<ClosedSearchView>,
    /// Brief notices for hosts that disconnected after reporting successfully.
    pub unreachable: Vec<(RemoteHost, String)>,
    /// Why opening a session failed.
    pub notice: Option<String>,
    /// The confirmation a Resume asks for, while it shows.
    pub resume: Option<AgentResumePromptView>,
    /// How much each agent's row shows, as the settings picker last saved it.
    pub agent_rows: mimux_wire::usage_display::SidebarAgentRows,
    /// How each row marks its running subagents, as the settings picker last saved it.
    pub subagent_mark: mimux_wire::usage_display::SidebarSubagentMark,
}

impl AgentsPanelView {
    /// How many rows the zones above Closed hold.
    #[must_use]
    pub fn active(&self) -> usize {
        self.needing_owner.len() + self.to_review.len() + self.working.len()
    }

    #[must_use]
    pub fn total(&self) -> usize {
        self.active() + self.closed.len()
    }

    /// Every agent's row, from the most urgent zone to Closed.
    pub fn rows(&self) -> impl Iterator<Item = &AgentRowView> {
        self.needing_owner
            .iter()
            .filter_map(NeedsYouRow::agent)
            .chain(&self.to_review)
            .chain(&self.working)
            .chain(&self.closed)
    }

    /// Every agent's row, as [`Self::rows`] orders them.
    pub fn rows_mut(&mut self) -> impl Iterator<Item = &mut AgentRowView> {
        self.needing_owner
            .iter_mut()
            .filter_map(NeedsYouRow::agent_mut)
            .chain(&mut self.to_review)
            .chain(&mut self.working)
            .chain(&mut self.closed)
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

/// Where a row sits.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AgentZone {
    NeedsYou,
    /// Done or ended, waiting for the owner to close it.
    ToReview,
    Working,
    Closed,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AgentState {
    /// Working, or done while its subagents still work for it.
    Working,
    Waiting,
    /// No turn runs; the ending is absent until a turn ends after the agent registered.
    Done(Option<AgentTurnEnding>),
    Errored,
    /// Its thread ended, so no agent runs it.
    Ended(AgentThreadEndReason),
}

/// Whether a row shows what its thread does now.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum AgentRowFreshness {
    #[default]
    Current,
    /// Its host is not connected now, so it shows what the host last replicated.
    Stale,
}

/// A linked task, with its title once the agent's machine resolved it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AgentLinkedTask {
    pub id: AgentTaskId,
    pub title: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AgentRowView {
    pub key: AgentKey,
    pub session: HostSession,
    pub zone: AgentZone,
    pub state: AgentState,
    /// The activity the row shows, which a close covers.
    pub revision: AgentActivityRevision,
    /// Such as `4m`: the turn's time while working, otherwise the time in the current state, which
    /// for a done agent reads `4m ago`, `stopped 4m ago` when its turn was stopped, or
    /// `ended 4m ago` once its thread ended; a closed row's says when it closed.
    pub elapsed: String,
    pub context_percent: Option<u8>,
    /// What the agent does now, such as `Bash: just test`, what it asks, or `2 agents running`
    /// with their types while delegating; how its turn or thread ended once done.
    pub activity: String,
    /// The first linked task.
    pub task: Option<AgentLinkedTask>,
    /// Which maker's icon marks the agent.
    pub harness: AgentHarness,
    /// The conversation's title, else the linked task's, else the session's name.
    pub title: String,
    pub pinned: bool,
    /// A close or reopen is waiting for the server's reply.
    pub reviewing: bool,
    /// What a waiting or failed agent asks of the owner.
    pub ask: Option<AgentAskView>,
    /// The thread ended, so it can resume in a new session.
    pub resumable: bool,
    /// The folder the thread works in on its session's machine, where a shell can open.
    pub working_directory: Option<ProjectPath>,
    pub freshness: AgentRowFreshness,
    /// Why closing, reopening, or resuming its thread failed, on a row that asks nothing.
    pub notice: Option<String>,
    /// The icon and color of the project that owns the session, as its tab draws them; the
    /// default appearance when no project does.
    pub project: ProjectAppearance,
    /// The subagents running for the agent, which its row marks.
    pub subagents: Option<AgentRowSubagents>,
    /// What the final message of the turn the agent finished asks, as its machine detected it.
    pub questions: Vec<AgentRowQuestion>,
}

/// A question a finished turn's final message asks the owner, which the row highlights.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AgentRowQuestion {
    pub kind: AgentRowQuestionKind,
    pub text: String,
    /// The options a choice offers; empty for other kinds.
    pub options: Vec<String>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AgentRowQuestionKind {
    /// Approves a next step the agent proposes.
    Confirmation,
    /// Picks among the options.
    Choice,
    /// Answers in the owner's own words.
    Open,
}

impl AgentRowQuestionKind {
    /// The tag the row puts before the question.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Confirmation => "Confirm",
            Self::Choice => "Choose",
            Self::Open => "Answer",
        }
    }
}

/// The subagents still running for a row's agent.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AgentRowSubagents {
    pub count: std::num::NonZeroU32,
    /// Such as `2 agents running · general-purpose, Explore`, which the mark's tooltip shows.
    pub summary: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AgentAnswerChoice {
    pub label: String,
    pub answer: AgentAnswer,
    /// The answer the row suggests, such as Allow once.
    pub suggested: bool,
}

/// What a row says of a question whose answer was typed into its dialog, which stays open, in
/// the words `agent_find` uses for it.
pub const ANSWER_TYPED_NOTE: &str = "Answer typed, dialog still open";

/// What a waiting or failed agent asks of the owner, with the answers its row offers.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AgentAskView {
    /// The pending command, question, message, or error.
    pub detail: String,
    /// Whether the detail is a command, drawn in the terminal font.
    pub detail_is_command: bool,
    /// None when only the agent's session can answer.
    pub answers: Vec<AgentAnswerChoice>,
    /// An answer was typed into the question dialog, which stays open, so the row offers no
    /// answers and points to the agent's terminal to finish it.
    pub answer_typed: bool,
    /// Why the last answer failed.
    pub notice: Option<String>,
    /// An answer is in flight.
    pub answering: bool,
}

fn ask_view(agent: &AgentStatus, notice: Option<String>, answering: bool) -> AgentAskView {
    let choice = |label: &str, answer, suggested| AgentAnswerChoice {
        label: label.to_owned(),
        answer,
        suggested,
    };
    let activity = &agent.activity;
    let choices = agent.answer_choices();
    let answers = match choices {
        Some(AgentAnswerChoices::Permission) => vec![
            choice("Allow once", AgentAnswer::AllowOnce, true),
            choice("Deny", AgentAnswer::Deny, false),
        ],
        Some(AgentAnswerChoices::Options(options)) => (0..)
            .zip(options)
            .map(|(index, option)| choice(option.as_ref(), AgentAnswer::Option(index), false))
            .collect(),
        Some(AgentAnswerChoices::Retry) => vec![choice("Retry turn", AgentAnswer::Retry, true)],
        Some(AgentAnswerChoices::InSession | AgentAnswerChoices::Typed) | None => Vec::new(),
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
        detail,
        detail_is_command,
        answers,
        answer_typed: choices == Some(AgentAnswerChoices::Typed),
        notice,
        answering,
    }
}
