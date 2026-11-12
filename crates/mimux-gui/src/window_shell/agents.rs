//! The Agents sidebar, after the MUX-0340 Lamp pick and the MUX-0343 lifecycle: every Claude Code
//! and Codex agent thread the window's server knows on this machine and its configured hosts, in
//! four zones. Agents that need the owner come first and offer their answers, beside the apps'
//! items that wait for the owner; then threads to review, which are done or ended and wait for the
//! owner to close them; then working agents; then the newest closed threads, in a list the owner
//! opens. The sessions the owner pinned lead their zone. Claude and Codex usage sits at the foot.
//!
//! The panel asks the desktop to answer agents, to open their sessions, to close, reopen, and
//! resume threads, and to have an app show an item through [`AgentRequest`]s, which
//! [`AgentReply`]s answer.

use std::{borrow::Cow, cell::OnceCell, collections::HashMap, sync::Arc, time::Duration};

use mimux_models::{
    HostSession, RemoteHost, RemoteHostTime, SessionName,
    agents::{
        AgentActivity, AgentActivityRevision, AgentAnswer, AgentAnswerChoices, AgentElapsed,
        AgentHarness, AgentKey, AgentPending, AgentResumeCommand, AgentResumedSession,
        AgentResumedSessionKind, AgentStatus, AgentTaskId, AgentThreadEndReason,
        AgentThreadHistory, AgentThreadKey, AgentTime, AgentTurnEnding, AgentsSnapshot,
        HostedAgent,
        thread_zones::{AgentThreadCounts, LocalReview, LocalReviews, ThreadZones, ZonedThread},
    },
    apps::{AppId, AppLink, AppName, items::AppFeed},
    claude_usage::ClaudeUsageSnapshot,
    project::{ProjectAppearance, ProjectId},
};
use mimux_wire::agents::{AgentAnswerRequest, AgentResumeRequest};

use self::{
    app_items::{AppItemKey, AppItemsFollowed, AppRevealFailure, NeedsYouRow},
    usage::UsageView,
};
use super::{
    ShellEvent, WindowEffect, WindowShell, side_panel::SidePanel, tab_menu::TabMenuAgent, tabs,
};

pub mod app_items;
mod rows;
pub mod usage;

pub use rows::{AgentReviewAction, AgentRowLines, AgentRowTask, AgentRowTitle, AgentTaskLine};

/// How long a row shows why its answer failed.
const NOTICE_DURATION: Duration = Duration::from_secs(8);
/// Bounds the notices showing at once, each on its own row or the panel's line.
const NOTICES_MAX: usize = 16;
/// The most sessions the owner can pin; pinning another forgets the earliest pin.
pub const PINNED_SESSIONS_MAX: usize = 64;
/// How long a resumed thread's row stops offering Resume, as long as its server refuses another
/// resume of it while the first one's agent starts.
const RESUME_PENDING_DURATION: Duration = Duration::from_mins(1);
/// Bounds the threads resumed lately that the panel remembers.
const RESUMED_MAX: usize = 16;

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
    /// Asks the app to show one of its items in its own window.
    Reveal {
        app: AppId,
        link: AppLink,
    },
    /// Closes the thread with this host's review, at the version the server holds.
    Close(AgentThreadKey),
    Reopen(AgentThreadKey),
    /// Resumes the thread in a new session on the host that owns it.
    Resume(AgentResumeRequest),
}

#[derive(Debug)]
pub struct AgentReply {
    pub id: AgentRequestId,
    pub outcome: AgentOutcome,
}

#[derive(Debug)]
pub enum AgentOutcome {
    Done,
    /// The thread resumed in this session, on the host that owns it.
    Resumed(AgentResumedSession),
    /// The request failed; the message explains how.
    Failed(String),
    /// The app did not show the item.
    RevealFailed(AppRevealFailure),
}

/// What the window does once a reply landed.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum AgentReplyEffect {
    Nothing,
    /// Opening a session failed, which the panel's notice alone says, so the sidebar shows.
    OpenFailed,
    /// A thread resumed in `session`, which the window shows: a project's session as its tab, a
    /// session outside every project in the quake window.
    OpenResumed {
        session: HostSession,
        kind: AgentResumedSessionKind,
    },
}

/// What a request was for, so its reply lands on the right row or panel.
#[derive(Clone, Debug)]
enum Pending {
    Answer(AgentKey),
    Open,
    Reveal(AppItemKey),
    /// The review shown while the server saves it.
    Review {
        key: AgentKey,
        review: LocalReview,
    },
    Resume(AgentKey),
}

/// Why an agent's last answer, review, or resume, an open, or a reveal failed.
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

/// The confirmation a Resume asks for before it starts a session.
#[derive(Clone, Debug)]
struct ResumePrompt {
    key: AgentKey,
    request: AgentResumeRequest,
    view: AgentResumePromptView,
}

/// What the Resume confirmation names: the thread, the host and directory its session starts in,
/// and the exact command it types there.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AgentResumePromptView {
    pub title: String,
    /// Such as `gus`, or `this machine (tower)`.
    pub host: String,
    pub directory: String,
    pub command: String,
    pub stage: AgentResumeStage,
}

/// How far the Resume confirmation got.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum AgentResumeStage {
    /// Confirming resumes the thread; `error` says why the last attempt failed.
    Ready {
        error: Option<String>,
    },
    Resuming,
}

#[derive(Debug, Default)]
pub struct AgentsPanel {
    snapshot: AgentsSnapshot,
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
    next_request: u64,
    pending: HashMap<AgentRequestId, Pending>,
    /// At most one per target, oldest first.
    notices: Vec<Notice>,
    resume: Option<ResumePrompt>,
    /// Threads resumed lately, the session each resumed in, and when.
    resumed: Vec<(AgentThreadKey, SessionName, AgentTime)>,
}

impl AgentsPanel {
    pub fn observe(&mut self, snapshot: AgentsSnapshot) {
        self.thread_counts.take();
        self.snapshot = snapshot;
        self.reviews.settle(None, &self.snapshot);
    }

    /// Takes the thread history the server sent, whole.
    pub fn observe_threads(&mut self, history: AgentThreadHistory) {
        self.thread_counts.take();
        self.threads = Some(history);
        self.reviews.settle(self.threads.as_ref(), &self.snapshot);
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

    /// Opens the Closed list or folds it; returns whether it is open now.
    pub fn toggle_closed(&mut self) -> bool {
        self.closed_open = !self.closed_open;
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

    /// Closes the thread of the row at `key`, which showed it at `revision`; `None` while a review
    /// of it is in flight. Its row moves to Closed while the server saves the review.
    pub fn close_thread(
        &mut self,
        key: &AgentKey,
        revision: AgentActivityRevision,
        now: AgentTime,
    ) -> Option<AgentRequest> {
        self.review(key, LocalReview::Closed { revision, at: now })
    }

    /// Reopens the closed thread of the row at `key`; `None` while a review of it is in flight.
    pub fn reopen_thread(&mut self, key: &AgentKey) -> Option<AgentRequest> {
        self.review(key, LocalReview::Reopened)
    }

    fn review(&mut self, key: &AgentKey, review: LocalReview) -> Option<AgentRequest> {
        if self.reviewing(key) {
            return None;
        }
        self.clear_notice(&NoticeTarget::Agent(key.clone()));
        self.thread_counts.take();
        let thread = key.thread.clone();
        let kind = match review {
            LocalReview::Closed { .. } => AgentRequestKind::Close(thread),
            LocalReview::Reopened => AgentRequestKind::Reopen(thread),
        };
        Some(self.request(
            Pending::Review {
                key: key.clone(),
                review,
            },
            kind,
        ))
    }

    /// Asks to confirm resuming the thread of the row at `key`, naming where and how it resumes;
    /// returns whether the confirmation shows, which it does only for an ended thread with a
    /// directory to resume in. Its last session may still run, since the host starts another.
    pub fn ask_resume(&mut self, key: &AgentKey) -> bool {
        let Some(history) = self.threads.as_ref() else {
            return false;
        };
        let Some(listing) = history
            .unclosed
            .iter()
            .chain(&history.closed)
            .find(|listing| listing.thread.key == key.thread)
        else {
            return false;
        };
        let thread = &listing.thread;
        let (Some(directory), Some(_)) = (&thread.working_directory, thread.ended) else {
            return false;
        };
        let host = match &key.host {
            Some(host) => host.to_string(),
            None => format!("this machine ({})", thread.owner),
        };
        let title = thread
            .title
            .as_ref()
            .map_or_else(|| thread.key.conversation.to_string(), ToString::to_string);
        let view = AgentResumePromptView {
            title,
            host,
            directory: directory.to_string(),
            command: AgentResumeCommand::from_thread(thread).to_string(),
            stage: AgentResumeStage::Ready { error: None },
        };
        self.resume = Some(ResumePrompt {
            key: key.clone(),
            request: AgentResumeRequest {
                host: key.host.clone(),
                thread: key.thread.clone(),
            },
            view,
        });
        true
    }

    /// Resumes the thread the confirmation names; `None` without one or while it resumes.
    pub fn confirm_resume(&mut self) -> Option<AgentRequest> {
        let prompt = self.resume.as_mut()?;
        if prompt.view.stage == AgentResumeStage::Resuming {
            return None;
        }
        prompt.view.stage = AgentResumeStage::Resuming;
        let (key, request) = (prompt.key.clone(), prompt.request.clone());
        Some(self.request(Pending::Resume(key), AgentRequestKind::Resume(request)))
    }

    /// The Resume confirmation, while it shows.
    #[must_use]
    pub fn resume_prompt(&self) -> Option<AgentResumePromptView> {
        self.resume.as_ref().map(|prompt| prompt.view.clone())
    }

    /// Dismisses the confirmation; a resume already in flight still opens its session.
    pub fn cancel_resume(&mut self) {
        self.resume = None;
    }

    pub fn open(&mut self, session: HostSession) -> AgentRequest {
        self.request(Pending::Open, AgentRequestKind::Open(session))
    }

    /// Says on the panel's own line, from `now`, why the window could not show a session.
    pub fn show_open_failure(&mut self, message: String, now: AgentTime) {
        self.show_notice(NoticeTarget::Panel, message, now);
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

    /// Applies a reply; `now` starts a failure notice's display. Returns what
    /// the window does next: a failed open shows the sidebar, whose notice alone says why, and a
    /// resumed thread's session opens. A failed reveal says why on its item's row.
    pub fn reply(&mut self, reply: AgentReply, now: AgentTime) -> AgentReplyEffect {
        let Some(pending) = self.pending.remove(&reply.id) else {
            return AgentReplyEffect::Nothing;
        };
        if matches!(pending, Pending::Review { .. }) {
            self.thread_counts.take();
        }
        match (pending, reply.outcome) {
            (Pending::Answer(key), AgentOutcome::Failed(message)) => {
                self.show_notice(NoticeTarget::Agent(key), message, now);
            }
            (Pending::Open, AgentOutcome::Failed(message)) => {
                self.show_notice(NoticeTarget::Panel, message, now);
                return AgentReplyEffect::OpenFailed;
            }
            (Pending::Reveal(item), AgentOutcome::RevealFailed(failure)) => {
                let message = failure.message(&self.app_items.name(&item.app));
                self.show_notice(NoticeTarget::Item(item), message, now);
            }
            (Pending::Reveal(item), AgentOutcome::Failed(message)) => {
                self.show_notice(NoticeTarget::Item(item), message, now);
            }
            (Pending::Reveal(item), _) => self.clear_notice(&NoticeTarget::Item(item)),
            (Pending::Review { key, review }, AgentOutcome::Failed(message)) => {
                let verb = match review {
                    LocalReview::Closed { .. } => "close",
                    LocalReview::Reopened => "reopen",
                };
                let message = format!("Couldn't {verb} it: {message}");
                self.show_notice(NoticeTarget::Agent(key), message, now);
            }
            (Pending::Review { key, review }, _) => {
                self.reviews.record(key.thread, review);
            }
            (Pending::Resume(key), AgentOutcome::Resumed(resumed)) => {
                if self.resume.as_ref().is_some_and(|prompt| prompt.key == key) {
                    self.resume = None;
                }
                self.remember_resumed(key.thread.clone(), resumed.session.clone(), now);
                let session = match key.host {
                    Some(host) => HostSession::remote(host, resumed.session),
                    None => HostSession::local(resumed.session),
                };
                return AgentReplyEffect::OpenResumed {
                    session,
                    kind: resumed.kind,
                };
            }
            (Pending::Resume(key), outcome) => {
                let message = match outcome {
                    AgentOutcome::Failed(message) => message,
                    _ => "the server sent no session".to_owned(),
                };
                if let Some(prompt) = self.resume.as_mut().filter(|prompt| prompt.key == key) {
                    prompt.view.stage = AgentResumeStage::Ready {
                        error: Some(message),
                    };
                } else {
                    let message = format!("Couldn't resume it: {message}");
                    self.show_notice(NoticeTarget::Agent(key), message, now);
                }
            }
            (
                Pending::Answer(_) | Pending::Open,
                AgentOutcome::Done | AgentOutcome::Resumed(_) | AgentOutcome::RevealFailed(_),
            ) => {}
        }
        AgentReplyEffect::Nothing
    }

    fn remember_resumed(&mut self, thread: AgentThreadKey, session: SessionName, now: AgentTime) {
        self.resumed.retain(|(held, _, _)| *held != thread);
        if self.resumed.len() == RESUMED_MAX {
            self.resumed.remove(0);
        }
        self.resumed.push((thread, session, now));
    }

    /// The session `thread` resumed in, while its server would refuse another resume.
    fn resumed_in(&self, thread: &AgentThreadKey, now: AgentTime) -> Option<&SessionName> {
        self.resumed
            .iter()
            .find(|(held, _, at)| held == thread && later(*at, RESUME_PENDING_DURATION) > now)
            .map(|(_, session, _)| session)
    }

    /// Drops the notice at `target`, leaving those elsewhere.
    fn clear_notice(&mut self, target: &NoticeTarget) {
        self.notices.retain(|notice| notice.target != *target);
    }

    /// Shows `message` at `target` from `now`, in place of the notice there, and forgets the
    /// notices that expired.
    fn show_notice(&mut self, target: NoticeTarget, message: String, now: AgentTime) {
        self.notices
            .retain(|notice| notice.target != target && notice.until > now);
        if self.notices.len() == NOTICES_MAX {
            self.notices.remove(0);
        }
        self.notices.push(Notice {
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

    fn reviewing(&self, key: &AgentKey) -> bool {
        self.pending.values().any(
            |pending| matches!(pending, Pending::Review { key: reviewing, .. } if reviewing.thread == key.thread),
        )
    }

    fn projected_reviews(&self) -> Cow<'_, LocalReviews> {
        let mut reviews = Cow::Borrowed(&self.reviews);
        for pending in self.pending.values() {
            if let Pending::Review { key, review } = pending {
                reviews.to_mut().record(key.thread.clone(), *review);
            }
        }
        reviews
    }

    /// Where `session` stands among the pins, earliest first.
    fn pin_order(&self, session: &HostSession) -> Option<usize> {
        self.pinned.iter().position(|pinned| pinned == session)
    }

    /// `agent`'s row in the needs-you zone at `now`, with what it asks.
    fn needs_row(&self, agent: HostedAgent<'_>, now: AgentTime) -> AgentRowView {
        let mut row = rows::live_row(agent, AgentZone::NeedsYou, now);
        row.pinned = self.pin_order(&row.session).is_some();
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
        row.reviewing = self.reviewing(&row.key);
        row.notice = self.notice_for(&NoticeTarget::Agent(row.key.clone()), now);
        Some(row)
    }

    /// `rows` with the pinned sessions' leading as they were pinned.
    fn lead_with_pins(&self, mut rows: Vec<AgentRowView>) -> Vec<AgentRowView> {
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
        let reviews = self.projected_reviews();
        let zones = ThreadZones::new(&self.snapshot, self.threads.as_ref(), &reviews);
        self.thread_counts.get_or_init(|| zones.counts());
        let mut needing_owner: Vec<_> = zones
            .needs_owner
            .iter()
            .map(|agent| (self.needs_row(*agent, now), agent.since()))
            .collect();
        needing_owner.sort_by_key(|(row, _)| self.pin_order(&row.session).unwrap_or(usize::MAX));
        let thread_rows = |threads: &[ZonedThread<'_>], zone| {
            threads
                .iter()
                .filter_map(|thread| self.thread_row(thread, zone, now))
                .collect::<Vec<_>>()
        };
        let to_review = self.lead_with_pins(thread_rows(&zones.to_review, AgentZone::ToReview));
        let working = self.lead_with_pins(thread_rows(&zones.working, AgentZone::Working));
        let closed: Vec<AgentRowView> = zones
            .closed
            .iter()
            .filter_map(|closed| {
                let mut row = self.thread_row(&closed.thread, AgentZone::Closed, now)?;
                row.elapsed = rows::closed_elapsed(closed.at, now);
                Some(row)
            })
            .collect();
        let mut items = self.app_items.rows(now);
        for item in &mut items {
            item.notice = self.notice_for(&NoticeTarget::Item(item.key.clone()), now);
        }
        let needing_owner = app_items::merge_needs_you(needing_owner, items);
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
            unreachable,
            notice: self.notice_for(&NoticeTarget::Panel, now),
            resume: self.resume.as_ref().map(|prompt| prompt.view.clone()),
            agent_rows: usage_choices.agent_rows,
        }
    }

    /// The failure shown at `now` at `target`.
    fn notice_for(&self, target: &NoticeTarget, now: AgentTime) -> Option<String> {
        self.notices
            .iter()
            .find(|notice| notice.until > now && notice.target == *target)
            .map(|notice| notice.message.clone())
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
    /// Brief notices for hosts that disconnected after reporting successfully.
    pub unreachable: Vec<(RemoteHost, String)>,
    /// Why opening a session failed.
    pub notice: Option<String>,
    /// The confirmation a Resume asks for, while it shows.
    pub resume: Option<AgentResumePromptView>,
    /// How much each agent's row shows, as the settings picker last saved it.
    pub agent_rows: mimux_wire::usage_display::SidebarAgentRows,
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
    pub freshness: AgentRowFreshness,
    /// Why closing, reopening, or resuming its thread failed, on a row that asks nothing.
    pub notice: Option<String>,
    /// The icon and color of the project that owns the session, as its tab draws them; the
    /// default appearance when no project does.
    pub project: ProjectAppearance,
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
    /// None when only the agent's session can answer.
    pub answers: Vec<AgentAnswerChoice>,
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

impl WindowShell {
    /// What the Agents sidebar draws at `now`.
    #[must_use]
    pub fn agents_panel(
        &self,
        now: AgentTime,
        usage_choices: &mimux_wire::usage_display::UsageDisplayChoices,
    ) -> AgentsPanelView {
        let mut view = self.agents.view(now, usage_choices);
        for row in view.rows_mut() {
            row.project = self.session_appearance(&row.session);
        }
        for item in view.items_mut() {
            if let Some(project) = &item.project {
                item.appearance = self.project_appearance(project);
            }
        }
        view
    }

    /// The appearance of `project` as the latest catalog says; the default one when it lists
    /// none of its sessions.
    pub(super) fn project_appearance(&self, project: &ProjectId) -> ProjectAppearance {
        self.catalog
            .as_ref()
            .and_then(|catalog| {
                catalog
                    .sessions
                    .iter()
                    .find(|entry| entry.project == *project)
            })
            .map(|entry| entry.appearance.clone())
            .unwrap_or_default()
    }

    /// The appearance of the project that owns `session`, as its tab or else the latest catalog
    /// says; the default one when no project does.
    pub(super) fn session_appearance(&self, session: &HostSession) -> ProjectAppearance {
        let from_tab = self
            .tabs
            .sessions()
            .iter()
            .find(|tab| tab.session() == session)
            .and_then(|tab| self.current_project(tab))
            .map(|project| project.appearance);
        from_tab
            .or_else(|| {
                let catalog = self.catalog.as_ref()?;
                let entry = catalog
                    .sessions
                    .iter()
                    .find(|entry| entry.session == *session)?;
                Some(entry.appearance.clone())
            })
            .unwrap_or_default()
    }

    /// How many agents wait on the owner or failed.
    #[must_use]
    pub fn agents_needing_owner(&self) -> usize {
        self.agents.needs_owner()
    }

    /// How many agent threads wait for the owner's review.
    #[must_use]
    pub fn agents_to_review(&self) -> usize {
        self.agents.to_review()
    }

    /// Sends the request `ask` makes of the panel, unless the window is closing or it makes none.
    pub(super) fn send_agent_request(
        &mut self,
        ask: impl FnOnce(&mut AgentsPanel) -> Option<AgentRequest>,
    ) {
        if self.closing {
            return;
        }
        if let Some(request) = ask(&mut self.agents) {
            self.send(ShellEvent::Agent(request));
        }
    }

    /// Closes the thread of the agent row at `key`, as the row showed it at `revision`.
    pub fn close_agent_thread(&mut self, key: &AgentKey, revision: AgentActivityRevision) {
        self.send_agent_request(|agents| agents.close_thread(key, revision, current_agent_time()));
    }

    pub fn reopen_agent_thread(&mut self, key: &AgentKey) {
        self.send_agent_request(|agents| agents.reopen_thread(key));
    }

    /// Asks to confirm resuming the thread of the agent row at `key`.
    pub fn ask_agent_resume(&mut self, key: &AgentKey) {
        if !self.closing {
            self.agents.ask_resume(key);
        }
    }

    /// Resumes the thread the Resume confirmation names.
    pub fn confirm_agent_resume(&mut self) {
        self.send_agent_request(AgentsPanel::confirm_resume);
    }

    /// Shows a resumed thread's session: a project's session as its tab, a session outside every
    /// project in the quake window.
    pub(super) fn open_resumed_session(
        &mut self,
        session: HostSession,
        kind: AgentResumedSessionKind,
    ) {
        match kind {
            AgentResumedSessionKind::Project => self.open_agent_session(session),
            AgentResumedSessionKind::Scratch => {
                self.effects.push(WindowEffect::OpenInQuake(session));
            }
        }
    }

    /// The Resume confirmation, while it shows.
    #[must_use]
    pub fn agent_resume_prompt(&self) -> Option<AgentResumePromptView> {
        self.agents.resume_prompt()
    }

    pub fn cancel_agent_resume(&mut self) {
        self.agents.cancel_resume();
    }

    /// Says in the Agents sidebar, which shows, why the quake window did not show a resumed
    /// session.
    pub fn quake_open_failed(&mut self, message: String) {
        self.agents.show_open_failure(message, current_agent_time());
        self.open_side_panel(SidePanel::Agents);
    }

    /// Opens the Agents sidebar's Closed list or folds it; returns whether it is open now.
    pub fn toggle_agent_closed_list(&mut self) -> bool {
        self.agents.toggle_closed()
    }

    /// Whether the Agents sidebar's Closed list is open.
    #[must_use]
    pub const fn agent_closed_list_open(&self) -> bool {
        self.agents.closed_open()
    }

    /// Opens the Closed list or folds it, as a previous launch left it.
    pub const fn restore_agent_closed_list(&mut self, open: bool) {
        self.agents.restore_closed_open(open);
    }

    /// Answers an agent as the panel showed it at `revision`, unless an answer to it is in flight.
    pub fn answer_agent(
        &mut self,
        key: &AgentKey,
        revision: AgentActivityRevision,
        answer: AgentAnswer,
    ) {
        if self.closing {
            return;
        }
        if let Some(request) = self.agents.answer(key, revision, answer) {
            self.send(ShellEvent::Agent(request));
        }
    }

    /// Shows an agent's session: its tab while attached, otherwise the desktop opens it, which
    /// reattaches a stopped tab as the palette does.
    pub fn open_agent_session(&mut self, session: HostSession) {
        if self.closing {
            return;
        }
        let tab = self
            .tabs
            .sessions()
            .iter()
            .find(|tab| tab.session() == &session)
            .map(tabs::SessionTab::id);
        match tab {
            Some(id) if self.stop(id).is_none() => self.select(id),
            // The quake keeps its own sessions and opens them itself.
            Some(_) | None if self.sessions.keeps_own_sessions() => self.open_session(session),
            Some(_) | None => {
                let request = self.agents.open(session);
                self.send(ShellEvent::Agent(request));
            }
        }
    }

    /// Asks the item's app to show it at `link` in the app's own window.
    pub fn reveal_app_item(&mut self, item: &AppItemKey, link: AppLink) {
        if !self.closing {
            let request = self.agents.reveal(item, link);
            self.send(ShellEvent::Agent(request));
        }
    }

    /// Opens the Agents panel where it shows `key`'s row, unfolding the Closed list for it.
    pub fn reveal_agent(&mut self, key: &AgentKey) {
        if self.open_side_panel(SidePanel::Agents) {
            self.agents.reveal_thread(key);
        }
    }

    /// Pins the session's agents to the top of the Agents sidebar, or unpins them.
    pub fn toggle_agent_pin(&mut self, session: HostSession) {
        self.agents.toggle_pin(session);
    }

    /// The sessions pinned to the top of the Agents sidebar, earliest first.
    #[must_use]
    pub fn pinned_agent_sessions(&self) -> &[HostSession] {
        self.agents.pinned_sessions()
    }

    /// Restores the pins a previous launch kept.
    pub fn restore_agent_pins(&mut self, sessions: impl IntoIterator<Item = HostSession>) {
        self.agents.restore_pins(sessions);
    }
}

#[cfg(test)]
mod tests;
