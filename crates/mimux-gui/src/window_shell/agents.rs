//! The Agents sidebar: every Claude Code and Codex agent thread the window's server knows on this
//! machine and its configured hosts, in four zones. Agents that need the owner come first and offer
//! their answers, beside the apps' items that wait for the owner; then threads to review, which are
//! done or ended and wait for the owner to close them; then working agents; then the newest closed
//! threads, in a list the owner opens. The sessions the owner pinned lead their zone. Claude and
//! Codex usage sits at the foot.
//!
//! The panel asks the desktop to answer agents, to open their sessions, to close, reopen, and
//! resume threads, and to have an app show an item through [`AgentRequest`]s, which
//! [`AgentReply`]s answer.
//!
//! This module holds the panel's state: what it observed from the server, the pins, the Closed
//! list's fold, and the counts the header shows. Its children own the rest: `requests` what the
//! panel asks and how replies land, `resume` the Resume confirmation, `closed_search` the Closed
//! list's search, `notices` why a request failed, `view` what the panel draws, and `window` the
//! window's Agents actions.

use std::{cell::OnceCell, collections::HashMap, sync::Arc, time::Duration};

use mimux_models::{
    HostSession, SessionName,
    agents::{
        AgentElapsed, AgentKey, AgentStatus, AgentThreadHistory, AgentThreadKey,
        AgentThreadListing, AgentTime, AgentsSnapshot, HostedAgent,
        thread_zones::{AgentThreadCounts, LocalReviews, ThreadZones, ZonedThread},
    },
    apps::{AppId, AppName, items::AppFeed},
    claude_usage::ClaudeUsageSnapshot,
};

use self::{app_items::AppItemsFollowed, notices::Notice, requests::Pending, resume::ResumePrompt};
use super::tab_menu::TabMenuAgent;

pub mod app_items;
mod branches;
mod closed_search;
pub mod desk_attention;
pub mod inbox;
mod jumps;
mod notices;
mod peek;
mod requests;
mod resume;
mod rows;
pub mod tour;
pub mod usage;
mod view;
mod window;

pub use branches::{
    BranchMark, BranchPush, BranchPushResult, BranchPushStatus, BranchRowView, BranchesView,
    ChipTone, PushAllResults, PushAllView, RemoteLabel, StatusChip, WorktreeLineView,
};
pub use closed_search::{ClosedSearchMore, ClosedSearchStatus, ClosedSearchView};
pub use peek::PeekScreen;
pub use requests::{
    AgentOutcome, AgentReply, AgentReplyEffect, AgentRequest, AgentRequestId, AgentRequestKind,
};
pub use resume::{AgentResumePromptView, AgentResumeStage};
pub use rows::{
    AgentElapsedTone, AgentReviewAction, AgentRowLines, AgentRowTask, AgentRowTitle, AgentTaskLine,
};
pub use view::{
    ANSWER_TYPED_NOTE, AgentAnswerChoice, AgentAskView, AgentLinkedTask, AgentRowFreshness,
    AgentRowQuestion, AgentRowQuestionKind, AgentRowSubagents, AgentRowView, AgentState, AgentZone,
    AgentsPanelView,
};
pub use window::agent_tab_session;

/// The most sessions the owner can pin; pinning another forgets the earliest pin.
pub const PINNED_SESSIONS_MAX: usize = 64;

#[derive(Debug, Default)]
pub struct AgentsPanel {
    snapshot: AgentsSnapshot,
    /// Whether the server sent its agents yet.
    observed: bool,
    /// Absent until the server sends one; a server that predates threads never does.
    threads: Option<AgentThreadHistory>,
    reviews: LocalReviews,
    thread_counts: OnceCell<AgentThreadCounts>,
    usage: ClaudeUsageSnapshot,
    app_items: AppItemsFollowed,
    /// Sessions whose agents stay at the top, in the order the owner pinned them.
    pinned: Vec<HostSession>,
    /// Whether the Closed list shows its rows.
    closed_open: bool,
    /// The Closed list's search, which shows what it found in place of the newest closed threads.
    closed_search: Option<closed_search::ClosedSearch>,
    next_request: u64,
    pending: HashMap<AgentRequestId, Pending>,
    /// At most one per target, oldest first.
    notices: Vec<Notice>,
    resume: Option<ResumePrompt>,
    /// Threads resumed lately, the session each resumed in, and when.
    resumed: Vec<(AgentThreadKey, SessionName, AgentTime)>,
    /// The last lines of the one agent's pane the inbox looks at.
    peek: Option<peek::Peek>,
    tour: Option<tour::AgentTour>,
    /// Where the jump to a waiting agent lands next.
    jumps: jumps::AgentJumps,
    /// The quake's needs-you sheet.
    inbox: inbox::AgentsInbox,
    /// The Branches zone's state.
    branches: branches::BranchesFollowed,
}

impl AgentsPanel {
    pub fn observe(&mut self, snapshot: AgentsSnapshot) {
        self.thread_counts.take();
        self.snapshot = snapshot;
        self.observed = true;
        self.reviews.settle(None, &self.snapshot);
    }

    /// Takes the thread history the server sent, whole.
    pub fn observe_threads(&mut self, history: AgentThreadHistory) {
        self.thread_counts.take();
        self.threads = Some(history);
        self.reviews.settle(self.threads.as_ref(), &self.snapshot);
    }

    #[must_use]
    pub const fn observed(&self) -> bool {
        self.observed
    }

    pub(crate) fn next_pending_session(
        &self,
        focused: Option<&HostSession>,
    ) -> Option<HostSession> {
        let sessions = self.tour_sessions();
        focused
            .and_then(|tab| sessions.iter().position(|session| session == tab))
            .and_then(|index| sessions.get(index + 1))
            .or_else(|| sessions.first())
            .cloned()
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

    /// Where `session` stands among the pins, earliest first.
    fn pin_order(&self, session: &HostSession) -> Option<usize> {
        self.pinned.iter().position(|pinned| pinned == session)
    }

    /// Opens the Closed list or folds it; returns whether it is open now.
    pub fn toggle_closed(&mut self) -> bool {
        self.closed_open.toggle();
        self.closed_open
    }

    #[must_use]
    pub const fn closed_open(&self) -> bool {
        self.closed_open
    }

    /// Opens the Closed list or folds it, as a previous launch left it.
    pub const fn restore_closed_open(&mut self, open: bool) {
        self.closed_open = open;
    }

    /// The agents that run in `session`, for its tab's mark.
    pub fn session_agents<'a>(
        &'a self,
        session: &'a HostSession,
    ) -> impl Iterator<Item = &'a AgentStatus> {
        self.snapshot.session_agents(session)
    }

    /// The agent threads that run in `session`, for its tab's menu.
    #[must_use]
    pub fn session_threads(&self, session: &HostSession) -> Vec<TabMenuAgent> {
        self.snapshot
            .session_agents(session)
            .map(|status| {
                let hosted = HostedAgent {
                    host: session.host(),
                    status,
                };
                TabMenuAgent {
                    key: hosted.key(),
                    title: rows::live_title(hosted),
                    harness: status.thread.harness,
                }
            })
            .collect()
    }

    /// The listing of `thread` in the thread history or among what the Closed list's search found.
    fn listing(&self, thread: &AgentThreadKey) -> Option<&AgentThreadListing> {
        self.threads
            .as_ref()
            .and_then(|history| {
                history
                    .unclosed
                    .iter()
                    .chain(&history.closed)
                    .find(|listing| listing.thread.key == *thread)
            })
            .or_else(|| self.closed_search.as_ref()?.listing(thread))
    }

    /// Opens the Closed list when `key`'s thread sits there, so the panel shows its row.
    pub fn reveal_thread(&mut self, key: &AgentKey) {
        let closed = {
            let reviews = self.projected_reviews();
            ThreadZones::new(&self.snapshot, self.threads.as_ref(), &reviews)
                .closed
                .iter()
                .any(|closed| match &closed.thread {
                    ZonedThread::Live(agent) => agent.key() == *key,
                    ZonedThread::Listed { key: listed, .. } => listed == key,
                })
        };
        if closed {
            self.closed_open = true;
        }
    }

    /// How many agents wait on the owner or failed without being closed, and apps' items wait for
    /// the owner, for the header's count.
    #[must_use]
    pub fn needs_owner(&self) -> usize {
        self.counts().needs_owner + self.app_items.needs_owner()
    }

    /// How many threads wait for the owner's review, for the header's tooltip.
    #[must_use]
    pub fn to_review(&self) -> usize {
        self.counts().to_review
    }

    fn counts(&self) -> AgentThreadCounts {
        *self.thread_counts.get_or_init(|| {
            ThreadZones::new(
                &self.snapshot,
                self.threads.as_ref(),
                &self.projected_reviews(),
            )
            .counts()
        })
    }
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
