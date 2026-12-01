//! Which zone each agent thread sits in: live agents joined with thread history, and reviews
//! this client wrote that the history has not confirmed yet.
//!
//! Live agents decide where a thread sits while the history trails them; a listing stands in for a
//! thread only when no live agent runs it. A thread shows in one zone at most, and one that has not
//! taken a turn shows in no active zone while it idles, until its owner reopens it.

use std::collections::HashSet;

use crate::{
    RemoteHost,
    agents::{
        AGENT_THREADS_CLOSED_SHOWN, AgentActivity, AgentActivityRevision, AgentHostName, AgentKey,
        AgentStatus, AgentThreadHistory, AgentThreadKey, AgentThreadListing,
        AgentThreadReviewState, AgentTime, AgentsOverview, AgentsSnapshot, HostedAgent,
    },
};

/// Bounds the reviews waiting for the history to confirm them, as when a server without the
/// history never does.
const LOCAL_REVIEWS_MAX: usize = 64;

/// A review this client wrote that the history has not confirmed yet.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LocalReview {
    /// Closed as the row showed it at `revision`, at `at` on this machine's clock.
    Closed {
        revision: AgentActivityRevision,
        at: AgentTime,
    },
    Reopened,
}

/// The reviews this client wrote, until the history confirms each or the thread moves on.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct LocalReviews {
    /// Oldest first.
    reviews: Vec<(AgentThreadKey, LocalReview)>,
}

impl LocalReviews {
    pub fn record(&mut self, thread: AgentThreadKey, review: LocalReview) {
        self.reviews.retain(|(held, _)| *held != thread);
        if self.reviews.len() == LOCAL_REVIEWS_MAX {
            self.reviews.remove(0);
        }
        self.reviews.push((thread, review));
    }

    /// The review this client wrote of `thread`, until the server's listing settles it.
    #[must_use]
    pub fn get(&self, thread: &AgentThreadKey) -> Option<LocalReview> {
        self.reviews
            .iter()
            .find(|(held, _)| held == thread)
            .map(|(_, review)| *review)
    }

    /// Forgets the reviews `history` confirms, and closes a new turn of its thread undid.
    pub fn settle(&mut self, history: Option<&AgentThreadHistory>, live: &AgentsSnapshot) {
        let local_host = history.and_then(|history| history.hosts.first().map(|host| &host.host));
        self.reviews.retain(|(thread, review)| match review {
            LocalReview::Closed { revision, .. } => {
                let confirmed = history
                    .and_then(|history| {
                        history
                            .closed
                            .iter()
                            .find(|listing| listing.thread.key == *thread)
                    })
                    .is_some_and(|listing| {
                        confirms_closed_review(listing, *revision, live, local_host)
                    });
                let moved_on = live.hosted_agents().any(|agent| {
                    agent.status.thread == *thread && agent.status.activity_revision > *revision
                });
                !confirmed && !moved_on
            }
            LocalReview::Reopened => {
                !history.is_some_and(|history| listed(&history.unclosed, thread))
            }
        });
    }
}

fn confirms_closed_review(
    listing: &AgentThreadListing,
    revision: AgentActivityRevision,
    live: &AgentsSnapshot,
    local_host: Option<&AgentHostName>,
) -> bool {
    listing.thread.version.activity_revision >= revision
        && live
            .hosted_agents()
            .filter(|agent| agent.status.thread == listing.thread.key)
            .all(|agent| is_live_owner(&listing.thread.owner, agent.host, local_host))
}

fn listed(listings: &[AgentThreadListing], thread: &AgentThreadKey) -> bool {
    listings.iter().any(|listing| listing.thread.key == *thread)
}

/// A thread a row shows: its live agent, or its listing when no live agent runs it.
#[derive(Clone, Debug)]
pub enum ZonedThread<'a> {
    Live(HostedAgent<'a>),
    Listed {
        listing: &'a AgentThreadListing,
        /// The configured host that owns it, absent for this machine.
        key: AgentKey,
    },
}

/// A closed thread, with when it closed.
#[derive(Clone, Debug)]
pub struct ClosedThread<'a> {
    pub thread: ZonedThread<'a>,
    pub at: AgentTime,
}

impl<'a> ClosedThread<'a> {
    /// The row of a closed thread a search found, keyed as the zones key `history`'s listings;
    /// `None` for a listing that is not closed or names no session.
    #[must_use]
    pub fn found(
        listing: &'a AgentThreadListing,
        history: Option<&AgentThreadHistory>,
    ) -> Option<Self> {
        let AgentThreadReviewState::Closed { at } = listing.state else {
            return None;
        };
        listing.thread.session.as_ref()?;
        let local_host = history.and_then(|history| history.hosts.first().map(|host| &host.host));
        let key = listing_key(listing, local_host)?;
        Some(Self {
            thread: ZonedThread::Listed { listing, key },
            at,
        })
    }
}

/// Every thread a client shows, by zone.
#[derive(Clone, Debug, Default)]
pub struct ThreadZones<'a> {
    /// Waiting agents, longest waiting first, then failed ones in the same order.
    pub needs_owner: Vec<HostedAgent<'a>>,
    /// Most recently done or ended first.
    pub to_review: Vec<ZonedThread<'a>>,
    /// Longest running first, then the listings of hosts not connected now, most recently active
    /// first.
    pub working: Vec<ZonedThread<'a>>,
    /// Most recently closed first, at most [`AGENT_THREADS_CLOSED_SHOWN`].
    pub closed: Vec<ClosedThread<'a>>,
}

/// Counts of threads in the active zones, independent of the live agents that mark sessions.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct AgentThreadCounts {
    pub needs_owner: usize,
    pub to_review: usize,
    pub working: usize,
}

impl<'a> ThreadZones<'a> {
    #[must_use]
    pub fn counts(&self) -> AgentThreadCounts {
        AgentThreadCounts {
            needs_owner: self.needs_owner.len(),
            to_review: self.to_review.len(),
            working: self.working.len(),
        }
    }

    /// Joins `live` with `history`, under the reviews this client wrote.
    pub fn new(
        live: &'a AgentsSnapshot,
        history: Option<&'a AgentThreadHistory>,
        reviews: &LocalReviews,
    ) -> Self {
        let overview = AgentsOverview::new(live);
        let local_host = history.and_then(|history| history.hosts.first().map(|host| &host.host));
        let closed_by = |agent: HostedAgent<'_>| closed_at(agent, history, local_host, reviews);
        let mut zones = ThreadZones::default();
        let mut shown: HashSet<&AgentThreadKey> = HashSet::new();
        for agent in overview.needs_owner {
            shown.insert(&agent.status.thread);
            let closed = if is_idle(agent.status) {
                closed_by(agent)
            } else {
                None
            };
            match closed {
                Some(at) => zones.closed.push(ClosedThread {
                    thread: ZonedThread::Live(agent),
                    at,
                }),
                None => zones.needs_owner.push(agent),
            }
        }
        let mut working = overview.working;
        working.sort_by_key(|agent| turn_since(agent.status));
        for agent in working {
            shown.insert(&agent.status.thread);
            zones.working.push(ZonedThread::Live(agent));
        }
        for agent in overview.unprompted {
            shown.insert(&agent.status.thread);
            if let Some(at) = closed_by(agent) {
                zones.closed.push(ClosedThread {
                    thread: ZonedThread::Live(agent),
                    at,
                });
            } else if is_reopened(agent, history, reviews) {
                zones.to_review.push(ZonedThread::Live(agent));
            }
        }
        for agent in overview.done {
            shown.insert(&agent.status.thread);
            match closed_by(agent) {
                Some(at) => zones.closed.push(ClosedThread {
                    thread: ZonedThread::Live(agent),
                    at,
                }),
                None => zones.to_review.push(ZonedThread::Live(agent)),
            }
        }
        let mut stale_working = history.map_or_else(Vec::new, |history| {
            zones.place_listings(history, local_host, reviews, &mut shown)
        });
        zones
            .to_review
            .sort_by_key(|thread| std::cmp::Reverse(review_since(thread)));
        stale_working.sort_by_key(|thread| std::cmp::Reverse(review_since(thread)));
        zones.working.extend(stale_working);
        zones
            .closed
            .sort_by_key(|closed| std::cmp::Reverse(closed.at));
        zones.closed.truncate(AGENT_THREADS_CLOSED_SHOWN);
        zones
    }

    /// Places each listing of `history` whose thread no row in `shown` holds yet, and returns the
    /// listings of hosts not connected now that ran, which follow the live working agents.
    fn place_listings(
        &mut self,
        history: &'a AgentThreadHistory,
        local_host: Option<&AgentHostName>,
        reviews: &LocalReviews,
        shown: &mut HashSet<&'a AgentThreadKey>,
    ) -> Vec<ZonedThread<'a>> {
        let mut stale_working = Vec::new();
        let listings = history.unclosed.iter().chain(&history.closed);
        for listing in listings.filter(|listing| listing.thread.session.is_some()) {
            if !shown.insert(&listing.thread.key) {
                continue;
            }
            let Some(key) = listing_key(listing, local_host) else {
                continue;
            };
            let thread = ZonedThread::Listed { listing, key };
            match listing_zone(listing, reviews.get(&listing.thread.key)) {
                ListingZone::Hidden => {}
                ListingZone::Working => stale_working.push(thread),
                ListingZone::ToReview => self.to_review.push(thread),
                ListingZone::Closed(at) => self.closed.push(ClosedThread { thread, at }),
            }
        }
        stale_working
    }
}

/// Where a listing without a live agent sits.
enum ListingZone {
    /// Its thread still runs on a connected host, whose live agents show it once named.
    Hidden,
    /// It ran when its host, not connected now, last replicated it.
    Working,
    ToReview,
    Closed(AgentTime),
}

fn listing_zone(listing: &AgentThreadListing, review: Option<LocalReview>) -> ListingZone {
    match (listing.state, review) {
        (_, Some(LocalReview::Closed { revision, at }))
            if listing.thread.version.activity_revision <= revision =>
        {
            ListingZone::Closed(at)
        }
        (AgentThreadReviewState::Closed { .. }, Some(LocalReview::Reopened)) => {
            ListingZone::ToReview
        }
        (AgentThreadReviewState::Closed { at }, _) => ListingZone::Closed(at),
        (AgentThreadReviewState::AwaitingReview, _) => ListingZone::ToReview,
        (AgentThreadReviewState::Open, _) if listing.stale && !listing.thread.is_idle() => {
            ListingZone::Working
        }
        (AgentThreadReviewState::Open, _) => ListingZone::Hidden,
    }
}

/// Whether nothing runs for a live agent: done or failed, with no subagent working for it.
fn is_idle(agent: &AgentStatus) -> bool {
    matches!(
        agent.activity,
        AgentActivity::Done(_) | AgentActivity::Errored(_)
    ) && agent.live_subagents == 0
}

/// When the live `agent`'s thread closed, if a review covers the activity it shows: this client's
/// own, else the history's, whose listing must be of the same owner for its revision to compare.
fn closed_at(
    agent: HostedAgent<'_>,
    history: Option<&AgentThreadHistory>,
    local_host: Option<&AgentHostName>,
    reviews: &LocalReviews,
) -> Option<AgentTime> {
    let revision = agent.status.activity_revision;
    match reviews.get(&agent.status.thread) {
        Some(LocalReview::Closed {
            revision: closed,
            at,
        }) if revision <= closed => {
            return Some(at);
        }
        Some(LocalReview::Reopened) => return None,
        Some(LocalReview::Closed { .. }) | None => {}
    }
    let listing = history?
        .closed
        .iter()
        .find(|listing| listing.thread.key == agent.status.thread)?;
    let same_owner = is_live_owner(&listing.thread.owner, agent.host, local_host);
    let covered = same_owner && revision <= listing.thread.version.activity_revision;
    match listing.state {
        AgentThreadReviewState::Closed { at } if covered => Some(at),
        AgentThreadReviewState::Closed { .. }
        | AgentThreadReviewState::Open
        | AgentThreadReviewState::AwaitingReview => None,
    }
}

/// Whether the owner reopened the live `agent`'s thread, which took no turn: this client's review
/// says so, else the history awaits its review, as only a reopen has a thread without a turn await
/// review.
fn is_reopened(
    agent: HostedAgent<'_>,
    history: Option<&AgentThreadHistory>,
    reviews: &LocalReviews,
) -> bool {
    match reviews.get(&agent.status.thread) {
        Some(LocalReview::Reopened) => true,
        Some(LocalReview::Closed { .. }) => false,
        None => history.is_some_and(|history| {
            history.unclosed.iter().any(|listing| {
                listing.thread.key == agent.status.thread
                    && listing.state == AgentThreadReviewState::AwaitingReview
            })
        }),
    }
}

fn is_live_owner(
    owner: &AgentHostName,
    live_host: Option<&RemoteHost>,
    local_host: Option<&AgentHostName>,
) -> bool {
    match (live_host, local_host) {
        (None, Some(local)) => owner == local,
        (Some(host), _) => owner.as_ref() == host.as_ref(),
        (None, None) => false,
    }
}

/// The key a listing's row takes, whose host is absent for this machine's threads, so a thread
/// keeps its row as it moves between its live agent and its listing.
fn listing_key(
    listing: &AgentThreadListing,
    local_host: Option<&AgentHostName>,
) -> Option<AgentKey> {
    let owner = &listing.thread.owner;
    let host = if Some(owner) == local_host {
        None
    } else {
        Some(RemoteHost::try_new(owner.as_ref().to_owned()).ok()?)
    };
    Some(AgentKey {
        host,
        thread: listing.thread.key.clone(),
    })
}

/// When a working agent's turn started, which orders its zone: a delegating agent's turn runs on
/// in its subagents after its main turn ended.
#[must_use]
pub fn turn_since(agent: &AgentStatus) -> AgentTime {
    agent.turn_started_at.unwrap_or(agent.activity_changed_at)
}

/// When a thread to review stopped doing anything, which orders its zone.
fn review_since(thread: &ZonedThread<'_>) -> AgentTime {
    match thread {
        ZonedThread::Live(agent) => agent.status.activity_changed_at,
        ZonedThread::Listed { listing, .. } => listing.thread.last_activity_at(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        SessionName,
        agents::{
            AgentConversationId, AgentFailure, AgentPending, AgentStatuses, AgentText,
            AgentThreadHost, RemoteHostAgents, RemoteHostAgentsObservation,
            thread::tests::{host, thread, version},
        },
        terminal_activity::TerminalPaneId,
    };

    fn at(value: i64) -> AgentTime {
        AgentTime::from_unix_micros(value)
    }

    fn status(name: &str, activity: AgentActivity, changed: i64) -> AgentStatus {
        AgentStatus {
            thread: AgentThreadKey {
                harness: crate::agents::AgentHarness::ClaudeCode,
                conversation: AgentConversationId::try_new(name.to_owned()).unwrap(),
            },
            session: SessionName::try_new(name.to_owned()).unwrap(),
            pane: TerminalPaneId::new(1),
            activity,
            activity_revision: AgentActivityRevision::new(10),
            step: None,
            turn_started_at: Some(at(changed)),
            activity_changed_at: at(changed),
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

    fn listing(name: &str, owner: &str, state: AgentThreadReviewState) -> AgentThreadListing {
        let mut thread = thread(owner, version(1, 10), 10);
        thread.key.conversation = AgentConversationId::try_new(name.to_owned()).unwrap();
        thread.session = SessionName::try_new(name.to_owned()).ok();
        AgentThreadListing {
            thread,
            state,
            stale: false,
        }
    }

    fn history() -> AgentThreadHistory {
        AgentThreadHistory {
            hosts: vec![AgentThreadHost {
                host: host("fixture-local"),
                closed_unlisted: false,
                sync: None,
            }],
            ..AgentThreadHistory::default()
        }
    }

    fn names(threads: &[ZonedThread<'_>]) -> Vec<String> {
        threads
            .iter()
            .map(|thread| match thread {
                ZonedThread::Live(agent) => agent.status.thread.conversation.to_string(),
                ZonedThread::Listed { listing, .. } => listing.thread.key.conversation.to_string(),
            })
            .collect()
    }

    #[test]
    fn a_thread_that_never_took_a_turn_sits_in_no_zone_until_its_first_turn_ends() {
        let mut unprompted = status("unprompted", AgentActivity::Done(None), 5);
        unprompted.turn_started_at = None;
        let mut offline = listing("offline", "fixture-gus", AgentThreadReviewState::Open);
        offline.thread.turn_started_at = None;
        offline.stale = true;
        let history = AgentThreadHistory {
            unclosed: vec![
                listing("unprompted", "fixture-local", AgentThreadReviewState::Open),
                offline,
            ],
            ..history()
        };
        let snapshot = AgentsSnapshot {
            local: AgentStatuses::try_new(vec![unprompted.clone()]).unwrap(),
            ..AgentsSnapshot::default()
        };
        let zones = ThreadZones::new(&snapshot, Some(&history), &LocalReviews::default());
        assert_eq!(zones.counts(), AgentThreadCounts::default());
        assert!(zones.closed.is_empty());

        let mut answered = unprompted;
        answered.activity = AgentActivity::Done(Some(crate::agents::AgentTurnEnding::Answered));
        answered.turn_started_at = Some(at(6));
        let snapshot = AgentsSnapshot {
            local: AgentStatuses::try_new(vec![answered]).unwrap(),
            ..AgentsSnapshot::default()
        };
        let zones = ThreadZones::new(&snapshot, Some(&history), &LocalReviews::default());
        assert_eq!(names(&zones.to_review), ["unprompted"]);
    }

    #[test]
    fn a_reopened_thread_that_never_took_a_turn_waits_for_review() {
        let mut unprompted = status("unprompted", AgentActivity::Done(None), 5);
        unprompted.turn_started_at = None;
        let mut confirmed = unprompted.clone();
        confirmed.thread.conversation =
            AgentConversationId::try_new("confirmed".to_owned()).unwrap();
        confirmed.session = SessionName::try_new("confirmed".to_owned()).unwrap();
        let mut ended = listing(
            "ended",
            "fixture-local",
            AgentThreadReviewState::AwaitingReview,
        );
        ended.thread.turn_started_at = None;
        let history = AgentThreadHistory {
            unclosed: vec![
                listing("unprompted", "fixture-local", AgentThreadReviewState::Open),
                listing(
                    "confirmed",
                    "fixture-local",
                    AgentThreadReviewState::AwaitingReview,
                ),
                ended,
            ],
            ..history()
        };
        let snapshot = AgentsSnapshot {
            local: AgentStatuses::try_new(vec![unprompted.clone(), confirmed]).unwrap(),
            ..AgentsSnapshot::default()
        };
        let mut reviews = LocalReviews::default();
        reviews.record(unprompted.thread.clone(), LocalReview::Reopened);
        let zones = ThreadZones::new(&snapshot, Some(&history), &reviews);
        let mut to_review = names(&zones.to_review);
        to_review.sort();
        assert_eq!(to_review, ["confirmed", "ended", "unprompted"]);
    }

    #[test]
    fn closing_a_reopened_thread_that_never_took_a_turn_moves_it_to_closed() {
        let mut unprompted = status("unprompted", AgentActivity::Done(None), 5);
        unprompted.turn_started_at = None;
        let history = AgentThreadHistory {
            unclosed: vec![listing(
                "unprompted",
                "fixture-local",
                AgentThreadReviewState::AwaitingReview,
            )],
            ..history()
        };
        let snapshot = AgentsSnapshot {
            local: AgentStatuses::try_new(vec![unprompted.clone()]).unwrap(),
            ..AgentsSnapshot::default()
        };
        let mut reviews = LocalReviews::default();
        reviews.record(
            unprompted.thread.clone(),
            LocalReview::Closed {
                revision: unprompted.activity_revision,
                at: at(30),
            },
        );
        let zones = ThreadZones::new(&snapshot, Some(&history), &reviews);
        assert_eq!(zones.counts(), AgentThreadCounts::default());
        assert_eq!(zones.closed.len(), 1);
        assert_eq!(zones.closed[0].at, at(30));
    }

    #[test]
    fn a_found_closed_listing_keys_like_the_history_and_skips_open_or_unnamed_threads() {
        let history = history();
        let closed = AgentThreadReviewState::Closed { at: at(40) };
        let local = listing("local", "fixture-local", closed);
        let found = ClosedThread::found(&local, Some(&history)).unwrap();
        assert_eq!(found.at, at(40));
        assert!(matches!(
            found.thread,
            ZonedThread::Listed {
                key: AgentKey { host: None, .. },
                ..
            }
        ));
        let remote = listing("remote", "fixture-remote", closed);
        let found = ClosedThread::found(&remote, Some(&history)).unwrap();
        assert!(matches!(
            found.thread,
            ZonedThread::Listed { key: AgentKey { host: Some(host), .. }, .. }
                if host.as_ref() == "fixture-remote"
        ));
        let open = listing(
            "open",
            "fixture-local",
            AgentThreadReviewState::AwaitingReview,
        );
        assert!(ClosedThread::found(&open, Some(&history)).is_none());
        let mut unnamed = listing("unnamed", "fixture-local", closed);
        unnamed.thread.session = None;
        assert!(ClosedThread::found(&unnamed, Some(&history)).is_none());
    }

    #[test]
    fn live_agents_keep_their_zones_over_trailing_history_and_order_delegated_turns() {
        let waiting = AgentActivity::Waiting(AgentPending::Input(
            AgentText::from_text("Continue?").unwrap(),
        ));
        let failed = AgentActivity::Errored(AgentFailure {
            kind: AgentText::from_text("fixture-error").unwrap(),
            message: None,
        });
        let mut working = status("working", AgentActivity::Working, 7);
        working.turn_started_at = Some(at(2));
        let mut delegated = status("delegated", AgentActivity::Done(None), 30);
        delegated.turn_started_at = Some(at(1));
        delegated.live_subagents = 1;
        let snapshot = AgentsSnapshot {
            local: AgentStatuses::try_new(vec![
                status("waiting-later", waiting.clone(), 5),
                status("waiting-first", waiting, 1),
                status("failed", failed, 0),
                working,
                delegated,
                status("done-first", AgentActivity::Done(None), 20),
                status("done-later", AgentActivity::Done(None), 10),
            ])
            .unwrap(),
            ..AgentsSnapshot::default()
        };
        let history = AgentThreadHistory {
            closed: ["waiting-first", "working", "delegated"]
                .map(|name| {
                    listing(
                        name,
                        "fixture-local",
                        AgentThreadReviewState::Closed { at: at(40) },
                    )
                })
                .into(),
            ..history()
        };
        let zones = ThreadZones::new(&snapshot, Some(&history), &LocalReviews::default());
        assert_eq!(
            zones
                .needs_owner
                .iter()
                .map(|agent| agent.status.session.as_ref())
                .collect::<Vec<_>>(),
            ["waiting-first", "waiting-later", "failed"]
        );
        assert_eq!(names(&zones.working), ["delegated", "working"]);
        assert_eq!(names(&zones.to_review), ["done-first", "done-later"]);
        assert!(zones.closed.is_empty());
    }

    #[test]
    fn history_closes_live_agents_only_at_a_covering_revision_from_the_same_owner() {
        let snapshot = AgentsSnapshot {
            local: AgentStatuses::try_new(
                ["local-closed", "local-newer", "local-other-owner"]
                    .map(|name| status(name, AgentActivity::Done(None), 1))
                    .into(),
            )
            .unwrap(),
            remote_hosts: vec![RemoteHostAgents {
                host: RemoteHost::try_new("fixture-remote".to_owned()).unwrap(),
                observation: RemoteHostAgentsObservation::Observed(
                    AgentStatuses::try_new(
                        ["remote-closed", "remote-other-owner"]
                            .map(|name| status(name, AgentActivity::Done(None), 1))
                            .into(),
                    )
                    .unwrap(),
                ),
                connection: crate::RemoteHostConnection::default(),
            }],
        };
        let mut history = AgentThreadHistory {
            closed: [
                ("local-closed", "fixture-local"),
                ("local-newer", "fixture-local"),
                ("local-other-owner", "fixture-remote"),
                ("remote-closed", "fixture-remote"),
                ("remote-other-owner", "fixture-local"),
            ]
            .map(|(name, owner)| {
                listing(name, owner, AgentThreadReviewState::Closed { at: at(20) })
            })
            .into(),
            ..history()
        };
        history.closed[1].thread.version.activity_revision = AgentActivityRevision::new(9);
        let zones = ThreadZones::new(&snapshot, Some(&history), &LocalReviews::default());
        assert_eq!(
            zones
                .closed
                .iter()
                .map(|closed| match &closed.thread {
                    ZonedThread::Live(agent) => agent.status.session.as_ref(),
                    ZonedThread::Listed { .. } => "unexpected listing",
                })
                .collect::<Vec<_>>(),
            ["local-closed", "remote-closed"]
        );
        assert_eq!(
            names(&zones.to_review),
            ["local-newer", "local-other-owner", "remote-other-owner"]
        );
    }

    #[test]
    fn local_reviews_override_history_until_live_activity_moves_past_the_review() {
        let snapshot = AgentsSnapshot {
            local: AgentStatuses::try_new(
                ["closed", "reopened", "advanced"]
                    .map(|name| status(name, AgentActivity::Done(None), 1))
                    .into(),
            )
            .unwrap(),
            ..AgentsSnapshot::default()
        };
        let mut history = AgentThreadHistory {
            closed: ["closed", "reopened", "advanced"]
                .map(|name| {
                    listing(
                        name,
                        "fixture-local",
                        AgentThreadReviewState::Closed { at: at(20) },
                    )
                })
                .into(),
            ..history()
        };
        history.closed[2].thread.version.activity_revision = AgentActivityRevision::new(9);
        let mut reviews = LocalReviews::default();
        for agent in snapshot.local.as_slice() {
            reviews.record(
                agent.thread.clone(),
                match agent.session.as_ref() {
                    "reopened" => LocalReview::Reopened,
                    "advanced" => LocalReview::Closed {
                        revision: AgentActivityRevision::new(9),
                        at: at(30),
                    },
                    _ => LocalReview::Closed {
                        revision: agent.activity_revision,
                        at: at(30),
                    },
                },
            );
        }
        let zones = ThreadZones::new(&snapshot, Some(&history), &reviews);
        assert_eq!(zones.closed.len(), 1);
        assert_eq!(zones.closed[0].at, at(30));
        assert_eq!(names(&zones.to_review), ["advanced", "reopened"]);
    }

    #[test]
    fn closed_history_confirms_reviews_at_a_covering_revision_from_the_live_owner() {
        let local = status("local", AgentActivity::Done(None), 1);
        let remote = status("remote", AgentActivity::Done(None), 1);
        let snapshot = AgentsSnapshot {
            local: AgentStatuses::try_new(vec![local.clone()]).unwrap(),
            remote_hosts: vec![RemoteHostAgents {
                host: RemoteHost::try_new("fixture-remote".to_owned()).unwrap(),
                observation: RemoteHostAgentsObservation::Observed(
                    AgentStatuses::try_new(vec![remote.clone()]).unwrap(),
                ),
                connection: crate::RemoteHostConnection::default(),
            }],
        };
        let closed = LocalReview::Closed {
            revision: AgentActivityRevision::new(10),
            at: at(30),
        };
        let mut reviews = LocalReviews::default();
        reviews.record(local.thread.clone(), closed);
        reviews.record(remote.thread.clone(), closed);
        let mut history = AgentThreadHistory {
            closed: [
                listing(
                    "local",
                    "fixture-local",
                    AgentThreadReviewState::Closed { at: at(20) },
                ),
                listing(
                    "remote",
                    "fixture-remote",
                    AgentThreadReviewState::Closed { at: at(20) },
                ),
            ]
            .into(),
            ..history()
        };
        for listing in &mut history.closed {
            listing.thread.version.activity_revision = AgentActivityRevision::new(9);
        }
        reviews.settle(Some(&history), &snapshot);
        assert_eq!(reviews.get(&local.thread), Some(closed));
        assert_eq!(reviews.get(&remote.thread), Some(closed));

        for listing in &mut history.closed {
            listing.thread.version.activity_revision = AgentActivityRevision::new(10);
        }
        history.closed[0].thread.owner = host("fixture-remote");
        history.closed[1].thread.owner = host("fixture-local");
        reviews.settle(Some(&history), &snapshot);
        assert_eq!(reviews.get(&local.thread), Some(closed));
        assert_eq!(reviews.get(&remote.thread), Some(closed));

        history.closed[0].thread.owner = host("fixture-local");
        history.closed[1].thread.owner = host("fixture-remote");
        let mut both_hosts = snapshot.clone();
        both_hosts.remote_hosts[0].observation = RemoteHostAgentsObservation::Observed(
            AgentStatuses::try_new(vec![local.clone(), remote.clone()]).unwrap(),
        );
        reviews.settle(Some(&history), &both_hosts);
        assert_eq!(reviews.get(&local.thread), Some(closed));
        assert_eq!(reviews.get(&remote.thread), None);

        reviews.settle(Some(&history), &snapshot);
        assert_eq!(reviews.get(&local.thread), None);
        assert_eq!(reviews.get(&remote.thread), None);

        reviews.record(local.thread.clone(), closed);
        history.closed[0].thread.owner = host("fixture-remote");
        reviews.settle(Some(&history), &AgentsSnapshot::default());
        assert_eq!(reviews.get(&local.thread), None);
    }

    #[test]
    fn listings_show_once_with_local_keys_and_stale_work_after_live_work() {
        let snapshot = AgentsSnapshot {
            local: AgentStatuses::try_new(vec![status("live", AgentActivity::Working, 1)]).unwrap(),
            ..AgentsSnapshot::default()
        };
        let mut local = listing(
            "local",
            "fixture-local",
            AgentThreadReviewState::AwaitingReview,
        );
        local.thread.activity_changed_at = at(40);
        let mut stale = listing("stale", "fixture-remote", AgentThreadReviewState::Open);
        stale.thread.activity = AgentActivity::Working;
        stale.stale = true;
        let mut unnamed = listing(
            "unnamed",
            "fixture-local",
            AgentThreadReviewState::AwaitingReview,
        );
        unnamed.thread.session = None;
        let history = AgentThreadHistory {
            unclosed: vec![
                local,
                stale,
                listing("connected", "fixture-remote", AgentThreadReviewState::Open),
                unnamed,
            ],
            closed: vec![listing(
                "local",
                "fixture-local",
                AgentThreadReviewState::Closed { at: at(50) },
            )],
            ..history()
        };
        let zones = ThreadZones::new(&snapshot, Some(&history), &LocalReviews::default());
        assert_eq!(names(&zones.to_review), ["local"]);
        assert_eq!(names(&zones.working), ["live", "stale"]);
        assert!(zones.closed.is_empty());
        assert!(matches!(
            &zones.to_review[0],
            ZonedThread::Listed {
                key: AgentKey { host: None, .. },
                ..
            }
        ));
        assert!(matches!(
            &zones.working[1],
            ZonedThread::Listed { key, .. }
                if key.host.as_ref().map(AsRef::as_ref) == Some("fixture-remote")
        ));
    }
}
