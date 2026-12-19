//! What the panel asks of the desktop: answers, opens, reveals, closes, reopens, and resumes, the
//! requests in flight, and how each reply lands on its row or the panel.

use std::borrow::Cow;

use mimux_models::{
    HostSession,
    agents::{
        AgentActivityRevision, AgentAnswer, AgentKey, AgentResumedSession, AgentResumedSessionKind,
        AgentThreadKey, AgentThreadListing, AgentTime,
        thread_zones::{LocalReview, LocalReviews},
    },
    apps::{AppActivationToken, AppId, AppLink},
    terminal_activity::TerminalPaneId,
};
use mimux_wire::agents::{AgentAnswerRequest, AgentResumeRequest};

use super::{
    AgentsPanel,
    app_items::{AppItemKey, AppRevealFailure},
    notices::NoticeTarget,
};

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
    /// Asks the app to show one of its items in its own window, which the click's activation
    /// token lets come forward.
    Reveal {
        app: AppId,
        link: AppLink,
        activation_token: Option<AppActivationToken>,
    },
    /// Closes the thread with this host's review, at the version the server holds.
    Close(AgentThreadKey),
    Reopen(AgentThreadKey),
    /// Resumes the thread in a new session on the host that owns it.
    Resume(AgentResumeRequest),
    /// Reads the last lines of the agent's pane, without attaching its session.
    Peek {
        session: HostSession,
        pane: TerminalPaneId,
    },
    /// Pushes the project's checked-out branch to GitHub.
    PushBranch(gtl_models::projects::catalogue::ProjectId),
    /// Sets this box's override, or clears it to follow the server default.
    UpdateBoxSync {
        project: gtl_models::projects::catalogue::ProjectId,
        enabled: Option<bool>,
    },
    /// Asks what Push all would push, without pushing.
    PlanPushAll,
    /// Pushes every project's branch push-all exclusions leave in.
    PushAll,
    /// Reads a page of the closed threads the words in `query` find, after `page_token`'s.
    SearchClosed {
        query: String,
        page_token: Option<String>,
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
    /// The thread resumed in this session, on the host that owns it.
    Resumed(AgentResumedSession),
    /// The request failed; the message explains how.
    Failed(String),
    /// The app did not show the item.
    RevealFailed(AppRevealFailure),
    /// The session runs outside every active project, so no profile tab opened for it.
    OutsideEveryProject,
    /// The last lines of a peeked pane, each ending in a newline.
    Peeked(String),
    /// How pushing one branch ended.
    Pushed(super::BranchPushResult),
    /// What Push all did, or would do in its dry run.
    PushedAll(super::PushAllResults),
    /// A page of the closed threads a search found, and the token of the page after it.
    ClosedFound {
        listings: Vec<AgentThreadListing>,
        next_page_token: Option<String>,
    },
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
    /// The session runs outside every active project, which the quake window keeps, so it shows
    /// there.
    OpenInQuake(HostSession),
}

/// What a request was for, so its reply lands on the right row or panel.
#[derive(Clone, Debug)]
pub(super) enum Pending {
    Answer(AgentKey),
    Open {
        session: HostSession,
        needs_owner: bool,
    },
    Reveal(AppItemKey),
    /// The review shown while the server saves it.
    Review {
        key: AgentKey,
        review: LocalReview,
    },
    Resume(AgentKey),
    Peek,
    PushBranch(gtl_models::projects::catalogue::ProjectId),
    UpdateBoxSync(gtl_models::projects::catalogue::ProjectId),
    PlanPushAll,
    PushAll,
    SearchClosed,
}

impl AgentsPanel {
    pub(super) fn request(&mut self, pending: Pending, kind: AgentRequestKind) -> AgentRequest {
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

    pub fn open(&mut self, session: HostSession) -> AgentRequest {
        self.request(
            Pending::Open {
                needs_owner: self.waiting_sessions().contains(&session),
                session: session.clone(),
            },
            AgentRequestKind::Open(session),
        )
    }

    /// Says on the panel's own line, from `now`, why the window could not show a session.
    pub fn show_open_failure(&mut self, message: String, now: AgentTime) {
        self.show_notice(NoticeTarget::Panel, message, now);
    }

    /// Asks the app to show the item at `link` in its own window, raising it with
    /// `activation_token`.
    pub fn reveal(
        &mut self,
        item: &AppItemKey,
        link: AppLink,
        activation_token: Option<AppActivationToken>,
    ) -> AgentRequest {
        self.request(
            Pending::Reveal(item.clone()),
            AgentRequestKind::Reveal {
                app: item.app.clone(),
                link,
                activation_token,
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
            (Pending::Open { .. }, AgentOutcome::Failed(message)) => {
                self.show_notice(NoticeTarget::Panel, message, now);
                return AgentReplyEffect::OpenFailed;
            }
            (Pending::Open { session, .. }, AgentOutcome::OutsideEveryProject) => {
                return AgentReplyEffect::OpenInQuake(session);
            }
            (Pending::Peek, outcome) => self.land_peek(reply.id, outcome),
            (Pending::SearchClosed, outcome) => self.land_closed_search(reply.id, outcome),
            (Pending::UpdateBoxSync(project), AgentOutcome::Failed(message)) => {
                self.show_notice(
                    NoticeTarget::Branch(project),
                    format!("Couldn't save box sync: {message}"),
                    now,
                );
            }
            (
                pending @ (Pending::PushBranch(_) | Pending::PlanPushAll | Pending::PushAll),
                outcome,
            ) => self.land_push(pending, outcome, now),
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
                return self.resume_succeeded(key, resumed, now);
            }
            (Pending::Resume(key), outcome) => self.resume_failed(key, outcome, now),
            (
                Pending::Answer(_) | Pending::Open { .. } | Pending::UpdateBoxSync(_),
                AgentOutcome::Done
                | AgentOutcome::Resumed(_)
                | AgentOutcome::RevealFailed(_)
                | AgentOutcome::OutsideEveryProject
                | AgentOutcome::Peeked(_)
                | AgentOutcome::Pushed(_)
                | AgentOutcome::PushedAll(_)
                | AgentOutcome::ClosedFound { .. },
            ) => {}
        }
        AgentReplyEffect::Nothing
    }

    pub(super) fn answering(&self, key: &AgentKey) -> bool {
        self.pending
            .values()
            .any(|pending| matches!(pending, Pending::Answer(answering) if answering == key))
    }

    pub(super) fn reviewing(&self, key: &AgentKey) -> bool {
        self.pending.values().any(
            |pending| matches!(pending, Pending::Review { key: reviewing, .. } if reviewing.thread == key.thread),
        )
    }

    pub(super) fn projected_reviews(&self) -> Cow<'_, LocalReviews> {
        let mut reviews = Cow::Borrowed(&self.reviews);
        for pending in self.pending.values() {
            if let Pending::Review { key, review } = pending {
                reviews.to_mut().record(key.thread.clone(), *review);
            }
        }
        reviews
    }
}
