//! Reviews close and reopen agent threads; with a thread's activity they decide when it counts
//! as closed.

use std::time::Duration;

use super::{
    AgentHostName, AgentRowMerge, AgentThread, AgentThreadVersion, AgentTime, AgentTurnsTaken,
    thread::epoch_after,
};

/// How long an idle thread awaits review before it counts as closed without one.
pub const AGENT_THREAD_SETTLE_AFTER: Duration = Duration::from_hours(7 * 24);

/// Orders the reviews written of one thread, on every host.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct AgentReviewEpoch(u64);

impl AgentReviewEpoch {
    #[must_use]
    pub const fn new(raw: u64) -> Self {
        Self(raw)
    }

    #[must_use]
    pub const fn get(self) -> u64 {
        self.0
    }
}

/// What a review decided, for the thread's version its author saw.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum AgentThreadReviewDecision {
    Closed(AgentThreadVersion),
    Reopened(AgentThreadVersion),
}

/// A host's decision about a thread; each thread has at most one.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AgentThreadReview {
    pub author: AgentHostName,
    pub epoch: AgentReviewEpoch,
    pub decision: AgentThreadReviewDecision,
    pub decided_at: AgentTime,
}

impl AgentThreadReview {
    /// The review `author` writes over `held`, the thread's review it holds: at an epoch past
    /// it, and no lower than the second it was decided in, as owner epochs are minted.
    #[must_use]
    pub fn write(
        held: Option<&Self>,
        author: AgentHostName,
        decision: AgentThreadReviewDecision,
        decided_at: AgentTime,
    ) -> Self {
        let held = held.map_or(0, |held| held.epoch.get());
        Self {
            author,
            epoch: AgentReviewEpoch::new(epoch_after(held, decided_at)),
            decision,
            decided_at,
        }
    }

    /// The review as `author`'s once its author was renamed to `author` at `now`: at a later
    /// epoch, so it outranks the old name's wherever peers hold it.
    #[must_use]
    pub fn renamed_to(self, author: AgentHostName, now: AgentTime) -> Self {
        Self {
            author,
            epoch: AgentReviewEpoch::new(epoch_after(self.epoch.get(), now)),
            ..self
        }
    }

    /// How a merge takes `pulled`, a review `peer` sent, over `held`: only a review's author
    /// sends it, and the higher epoch wins, then the higher author name.
    #[must_use]
    pub fn merge_pulled(held: Option<&Self>, pulled: &Self, peer: &AgentHostName) -> AgentRowMerge {
        if pulled.author != *peer {
            return AgentRowMerge::Rejected;
        }
        let taken =
            held.is_none_or(|held| (pulled.epoch, &pulled.author) > (held.epoch, &held.author));
        if taken {
            AgentRowMerge::Taken
        } else {
            AgentRowMerge::Kept
        }
    }
}

/// Whether a thread still runs, awaits its owner's review, or counts as closed.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum AgentThreadReviewState {
    /// Working, waiting, or delegating, or idle without having taken a turn or been reopened.
    Open,
    /// Done, failed, or ended after taking a turn or once reopened, and neither closed nor
    /// settled.
    AwaitingReview,
    Closed {
        at: AgentTime,
    },
}

impl AgentThread {
    /// The thread's state at `now` under `review`, its review if it has one.
    #[must_use]
    pub fn review_state(
        &self,
        review: Option<&AgentThreadReview>,
        now: AgentTime,
    ) -> AgentThreadReviewState {
        if let Some(at) = self.closed_at(review) {
            return AgentThreadReviewState::Closed { at };
        }
        match self.settled_at(review) {
            Some(at) if at <= now => AgentThreadReviewState::Closed { at },
            _ if self.is_idle()
                && (self.turns_taken() == AgentTurnsTaken::AtLeastOne
                    || self.is_reopened(review)) =>
            {
                AgentThreadReviewState::AwaitingReview
            }
            _ => AgentThreadReviewState::Open,
        }
    }

    /// The instant the thread counts as closed under `review` while nothing new happens to it:
    /// when a review closed it, else [`AGENT_THREAD_SETTLE_AFTER`] past its last activity while it
    /// is idle and not reopened at its version.
    #[must_use]
    pub fn settles_at(&self, review: Option<&AgentThreadReview>) -> Option<AgentTime> {
        self.closed_at(review).or_else(|| self.settled_at(review))
    }

    /// When `review` closed a version covering the thread's.
    fn closed_at(&self, review: Option<&AgentThreadReview>) -> Option<AgentTime> {
        let review = review?;
        match review.decision {
            AgentThreadReviewDecision::Closed(version) if version >= self.version => {
                Some(review.decided_at)
            }
            AgentThreadReviewDecision::Closed(_) | AgentThreadReviewDecision::Reopened(_) => None,
        }
    }

    /// Whether `review` reopened a version covering the thread's.
    fn is_reopened(&self, review: Option<&AgentThreadReview>) -> bool {
        matches!(
            review.map(|review| review.decision),
            Some(AgentThreadReviewDecision::Reopened(version)) if version >= self.version
        )
    }

    fn settled_at(&self, review: Option<&AgentThreadReview>) -> Option<AgentTime> {
        (self.is_idle() && !self.is_reopened(review)).then(|| {
            self.last_activity_at()
                .saturating_add(AGENT_THREAD_SETTLE_AFTER)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agents::{
        AgentActivity, AgentHostName, AgentSubagent, AgentSubagentId, AgentSubagents,
        AgentThreadEnd, AgentThreadEndReason, AgentTurnEnding,
        thread::tests::{host, thread, version},
    };

    const DAY_MICROS: i64 = 24 * 60 * 60 * 1_000_000;

    fn at(micros: i64) -> AgentTime {
        AgentTime::from_unix_micros(micros)
    }

    fn review(
        held: Option<&AgentThreadReview>,
        author: &AgentHostName,
        decision: AgentThreadReviewDecision,
    ) -> AgentThreadReview {
        AgentThreadReview::write(held, author.clone(), decision, at(5))
    }

    #[test]
    fn a_review_closes_the_versions_it_covers_and_new_activity_reopens_the_thread() {
        let tower = host("tower");
        let done = thread("tower", version(0, 4), 1);
        let closed = review(
            None,
            &tower,
            AgentThreadReviewDecision::Closed(version(0, 4)),
        );
        assert_eq!(
            done.review_state(Some(&closed), at(2)),
            AgentThreadReviewState::Closed { at: at(5) }
        );
        assert_eq!(done.settles_at(Some(&closed)), Some(at(5)));

        let mut working = thread("tower", version(0, 5), 6);
        working.activity = AgentActivity::Working;
        assert_eq!(
            working.review_state(Some(&closed), at(7)),
            AgentThreadReviewState::Open
        );
        assert_eq!(working.settles_at(Some(&closed)), None);
        let answered = thread("tower", version(0, 6), 8);
        assert_eq!(
            answered.review_state(Some(&closed), at(9)),
            AgentThreadReviewState::AwaitingReview
        );
    }

    #[test]
    fn an_idle_thread_awaits_review_only_once_it_took_a_turn() {
        let mut unprompted = thread("tower", version(0, 0), 1);
        unprompted.turn_started_at = None;
        assert_eq!(
            unprompted.review_state(None, at(2)),
            AgentThreadReviewState::Open
        );

        let mut answered = unprompted.clone();
        answered.activity = AgentActivity::Done(Some(AgentTurnEnding::Answered));
        assert_eq!(
            answered.review_state(None, at(2)),
            AgentThreadReviewState::AwaitingReview
        );
    }

    #[test]
    fn reopening_an_idle_thread_that_took_no_turn_returns_it_to_review() {
        let tower = host("tower");
        let mut unprompted = thread("tower", version(0, 3), 1);
        unprompted.activity = AgentActivity::Done(None);
        unprompted.turn_started_at = None;
        unprompted.ended = Some(AgentThreadEnd {
            at: at(1),
            reason: AgentThreadEndReason::PaneClosed,
        });
        let reopened = review(
            None,
            &tower,
            AgentThreadReviewDecision::Reopened(version(0, 3)),
        );
        assert_eq!(
            unprompted.review_state(Some(&reopened), at(30 * DAY_MICROS)),
            AgentThreadReviewState::AwaitingReview
        );

        let outdated = review(
            None,
            &tower,
            AgentThreadReviewDecision::Reopened(version(0, 2)),
        );
        assert_eq!(
            unprompted.review_state(Some(&outdated), at(2)),
            AgentThreadReviewState::Open
        );
    }

    #[test]
    fn a_claim_reopens_a_closed_thread_even_at_the_same_revision() {
        let tower = host("tower");
        let closed = review(
            None,
            &tower,
            AgentThreadReviewDecision::Closed(version(1, 9)),
        );
        let claimed = thread("gus", version(2, 9), 10);
        assert_eq!(
            claimed.review_state(Some(&closed), at(11)),
            AgentThreadReviewState::AwaitingReview
        );
    }

    #[test]
    fn an_idle_thread_settles_seven_days_after_its_last_activity_unless_reopened() {
        let tower = host("tower");
        let done = thread("tower", version(0, 3), DAY_MICROS);
        let settles = at(8 * DAY_MICROS);
        assert_eq!(done.settles_at(None), Some(settles));
        assert_eq!(
            done.review_state(None, at(8 * DAY_MICROS - 1)),
            AgentThreadReviewState::AwaitingReview
        );
        assert_eq!(
            done.review_state(None, settles),
            AgentThreadReviewState::Closed { at: settles }
        );

        let reopened = review(
            None,
            &tower,
            AgentThreadReviewDecision::Reopened(version(0, 3)),
        );
        assert_eq!(done.settles_at(Some(&reopened)), None);
        assert_eq!(
            done.review_state(Some(&reopened), at(30 * DAY_MICROS)),
            AgentThreadReviewState::AwaitingReview
        );
        // Activity after the reopen settles again.
        let later = thread("tower", version(0, 4), 2 * DAY_MICROS);
        assert_eq!(later.settles_at(Some(&reopened)), Some(at(9 * DAY_MICROS)));
    }

    #[test]
    fn running_and_delegating_threads_never_settle_but_ended_ones_do_from_their_end() {
        let mut delegating = thread("tower", version(0, 3), 0);
        delegating.subagents = AgentSubagents::new(
            [AgentSubagent {
                id: AgentSubagentId::try_new("a".to_owned()).unwrap(),
                agent_type: None,
            }],
            [],
            None,
        );
        assert_eq!(delegating.settles_at(None), None);
        assert_eq!(
            delegating.review_state(None, at(30 * DAY_MICROS)),
            AgentThreadReviewState::Open
        );

        let mut ended = thread("tower", version(0, 3), 0);
        ended.activity = AgentActivity::Working;
        ended.ended = Some(AgentThreadEnd {
            at: at(DAY_MICROS),
            reason: AgentThreadEndReason::PaneClosed,
        });
        assert_eq!(ended.settles_at(None), Some(at(8 * DAY_MICROS)));
        assert_eq!(
            ended.review_state(None, at(DAY_MICROS)),
            AgentThreadReviewState::AwaitingReview
        );
    }

    #[test]
    fn writing_a_review_steps_past_the_held_epoch_and_merges_keep_the_higher_epoch_then_author() {
        let tower = host("tower");
        let gus = host("gus");
        let first = review(
            None,
            &tower,
            AgentThreadReviewDecision::Closed(version(0, 1)),
        );
        let second = review(
            Some(&first),
            &gus,
            AgentThreadReviewDecision::Reopened(version(0, 1)),
        );
        assert_eq!(first.epoch.get(), 1);
        assert_eq!(second.epoch.get(), 2);
        // A host that forgot its reviews, its store wiped or put back, still writes past them.
        let decided = AgentTime::from_unix_micros(1_700_000_000 * 1_000_000 + 1);
        let written = |held| {
            AgentThreadReview::write(
                Some(&AgentThreadReview {
                    epoch: AgentReviewEpoch::new(held),
                    ..first.clone()
                }),
                tower.clone(),
                AgentThreadReviewDecision::Closed(version(0, 1)),
                decided,
            )
            .epoch
            .get()
        };
        assert_eq!(written(3), 1_700_000_000);
        assert_eq!(written(1_700_000_005), 1_700_000_006);
        let renamed = first.clone().renamed_to(host("atlas"), decided);
        assert_eq!(renamed.epoch.get(), 1_700_000_000);
        assert_eq!(
            AgentThreadReview::merge_pulled(Some(&first), &renamed, &host("atlas")),
            AgentRowMerge::Taken
        );

        assert_eq!(
            AgentThreadReview::merge_pulled(Some(&first), &second, &gus),
            AgentRowMerge::Taken
        );
        assert_eq!(
            AgentThreadReview::merge_pulled(Some(&second), &first, &tower),
            AgentRowMerge::Kept
        );
        assert_eq!(
            AgentThreadReview::merge_pulled(None, &second, &tower),
            AgentRowMerge::Rejected
        );
        // Two hosts that wrote over the same review: the higher author wins on both.
        let rival = review(
            Some(&first),
            &tower,
            AgentThreadReviewDecision::Closed(version(0, 2)),
        );
        assert_eq!(
            AgentThreadReview::merge_pulled(Some(&second), &rival, &tower),
            AgentRowMerge::Taken
        );
        assert_eq!(
            AgentThreadReview::merge_pulled(Some(&rival), &second, &gus),
            AgentRowMerge::Kept
        );
    }
}
