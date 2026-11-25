//! When a card that shows is sent again, and when it ends, within what the owner's phone and the
//! provider accept.

use std::{collections::VecDeque, time::Duration};

use mimux_models::{
    agents::AgentTime,
    phone_card::{
        PhoneCard, PhoneCardBudget, PhoneCardCounts, PhoneCardFailure, PhoneCardObservation,
    },
};

use crate::ports::{PHONE_CARD_START_REQUESTS, PhoneCardAttempts};

pub const PHONE_CARD_DURATION_MAX: Duration = Duration::from_hours(2);
/// How long a provider keeps a card that is no longer updated, past its longest run so that the
/// run's own end comes first.
pub const PHONE_CARD_STALE_AFTER: Duration =
    PHONE_CARD_DURATION_MAX.saturating_add(Duration::from_mins(10));
const PHONE_CARD_IDLE_MAX: Duration = Duration::from_hours(1);
const SEND_SPACING: Duration = Duration::from_mins(5);
const SEND_SPACING_NEEDS_OWNER: Duration = Duration::from_mins(1);
const SENDS_WINDOW: Duration = Duration::from_hours(1);
const SENDS_PER_WINDOW_MAX: usize = 12;
/// Updates kept back so the end can be sent.
const UPDATES_RESERVED: u32 = 2;
/// How long a rate limit that names no wait holds requests back.
const RATE_LIMIT_WAIT: Duration = Duration::from_mins(1);
const FAILURE_WAIT_FIRST: Duration = Duration::from_mins(1);
const FAILURE_WAIT_DOUBLINGS_MAX: u32 = 4;

/// The latest sends, starts and ends included, and the provider's latest rate limit, which both
/// outlast a run.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct PhoneCardSends {
    recent: VecDeque<AgentTime>,
    rate_limited_until: Option<AgentTime>,
}

impl PhoneCardSends {
    pub fn record(&mut self, at: AgentTime) {
        if self.recent.len() == SENDS_PER_WINDOW_MAX {
            self.recent.pop_front();
        }
        self.recent.push_back(at);
    }

    /// Holds every request back as the provider asked at `at`.
    pub fn record_rate_limit(&mut self, retry_after: Option<Duration>, at: AgentTime) {
        let until = at.saturating_add(retry_after.unwrap_or(RATE_LIMIT_WAIT));
        self.rate_limited_until = self.rate_limited_until.max(Some(until));
    }

    /// Why no card may start at `now`, if so.
    #[must_use]
    pub fn start_refusal(&self, now: AgentTime) -> Option<PhoneCardFailure> {
        if let Some(wait) = wait_left(self.rate_limited_until, now) {
            return Some(PhoneCardFailure::RateLimited {
                retry_after: Some(wait),
            });
        }
        wait_left(self.room_at(), now)
            .map(|retry_after| PhoneCardFailure::HourlyLimit { retry_after })
    }

    /// When the window next has room, once it has filled.
    fn room_at(&self) -> Option<AgentTime> {
        let oldest = self.recent.front()?;
        (self.recent.len() == SENDS_PER_WINDOW_MAX).then(|| oldest.saturating_add(SENDS_WINDOW))
    }
}

fn wait_left(until: Option<AgentTime>, now: AgentTime) -> Option<Duration> {
    let micros = until?.unix_micros().saturating_sub(now.unix_micros());
    let wait = Duration::from_micros(u64::try_from(micros).ok()?);
    (!wait.is_zero()).then_some(wait)
}

/// Holds requests back longer after each failure in a row.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
struct PhoneCardBackoff {
    failures: u32,
    until: Option<AgentTime>,
}

impl PhoneCardBackoff {
    fn record_failure(&mut self, at: AgentTime) {
        let wait = FAILURE_WAIT_FIRST * 2_u32.pow(self.failures.min(FAILURE_WAIT_DOUBLINGS_MAX));
        self.failures = self.failures.saturating_add(1);
        self.until = Some(at.saturating_add(wait));
    }
}

/// One showing of the card, from the send that started it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PhoneCardRun {
    started_at: AgentTime,
    shown: PhoneCardCounts,
    shown_at: AgentTime,
    observed: PhoneCardObservation,
    changed_at: AgentTime,
    backoff: PhoneCardBackoff,
}

impl PhoneCardRun {
    /// A run whose start sent `observed`'s card at `at`.
    #[must_use]
    pub fn new(observed: PhoneCardObservation, at: AgentTime) -> Self {
        Self {
            started_at: at,
            shown: observed.counts,
            shown_at: at,
            observed,
            changed_at: at,
            backoff: PhoneCardBackoff::default(),
        }
    }

    /// When it ends at the latest.
    #[must_use]
    pub fn until(&self) -> AgentTime {
        self.started_at.saturating_add(PHONE_CARD_DURATION_MAX)
    }

    pub fn observe(&mut self, observed: PhoneCardObservation, at: AgentTime) {
        if self.observed.counts != observed.counts {
            self.changed_at = at;
        }
        self.observed = observed;
    }

    pub fn record_sent(&mut self, card: &PhoneCard, at: AgentTime) {
        self.shown = card.counts();
        self.shown_at = at;
        self.backoff = PhoneCardBackoff::default();
    }

    /// Records an update that failed at `at`, which holds the next one back.
    pub fn record_failure(&mut self, at: AgentTime) {
        self.backoff.record_failure(at);
    }

    /// The end of this run's card, which earlier failures do not hold back.
    #[must_use]
    pub fn ending(&self) -> PhoneCardEnding {
        PhoneCardEnding::new(self.started_at)
    }

    fn ends_idle_at(&self) -> Option<AgentTime> {
        (!self.observed.agents_work).then(|| self.changed_at.saturating_add(PHONE_CARD_IDLE_MAX))
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PhoneCardEndReason {
    /// It showed for as long as a card may.
    Expired,
    /// It stayed the same while no agent worked.
    Idle,
    /// The month's updates are used up but for those that end it.
    BudgetSpent,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PhoneCardDecision {
    Send {
        card: PhoneCard,
        attempts: PhoneCardAttempts,
    },
    /// Nothing is due before this moment unless the observation changes.
    WaitUntil(AgentTime),
    End(PhoneCardEndReason),
}

/// A card that must leave the phone, until its end arrives or its provider lets it go stale.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PhoneCardEnding {
    stale_at: AgentTime,
    backoff: PhoneCardBackoff,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PhoneCardEndDecision {
    Send(PhoneCardAttempts),
    WaitUntil(AgentTime),
    /// The provider takes the card off the phone by itself by now.
    Stale,
    /// No update is left to end the card, so it stays until it goes stale.
    BudgetSpent,
}

impl PhoneCardEnding {
    /// The end of a card that started, or may have, at `started_at`.
    #[must_use]
    pub fn new(started_at: AgentTime) -> Self {
        Self {
            stale_at: started_at.saturating_add(PHONE_CARD_STALE_AFTER),
            backoff: PhoneCardBackoff::default(),
        }
    }

    /// Records an end that failed at `at`, which holds the next one back.
    pub fn record_failure(&mut self, at: AgentTime) {
        self.backoff.record_failure(at);
    }

    /// What happens at `now`, with `budget` left after the earlier `sends`. Neither the sends an
    /// hour nor the updates in reserve hold an end back.
    #[must_use]
    pub fn decide(
        &self,
        now: AgentTime,
        budget: PhoneCardBudget,
        sends: &PhoneCardSends,
    ) -> PhoneCardEndDecision {
        self.decide_after(self.backoff.until, now, budget, sends)
    }

    /// What happens at `now` when no later attempt follows, so earlier failures hold none back.
    #[must_use]
    pub fn decide_last(
        &self,
        now: AgentTime,
        budget: PhoneCardBudget,
        sends: &PhoneCardSends,
    ) -> PhoneCardEndDecision {
        self.decide_after(None, now, budget, sends)
    }

    fn decide_after(
        &self,
        backoff_until: Option<AgentTime>,
        now: AgentTime,
        budget: PhoneCardBudget,
        sends: &PhoneCardSends,
    ) -> PhoneCardEndDecision {
        if now >= self.stale_at {
            return PhoneCardEndDecision::Stale;
        }
        // Retrying an end spends the updates of cards to come, so later attempts are single.
        let attempts_max = if self.backoff.failures == 0 {
            u32::MAX
        } else {
            1
        };
        let Some(attempts) =
            PhoneCardAttempts::from_affordable(updates_beyond(budget, 0).min(attempts_max))
        else {
            return PhoneCardEndDecision::BudgetSpent;
        };
        match backoff_until.max(sends.rate_limited_until) {
            Some(due_at) if due_at > now => {
                PhoneCardEndDecision::WaitUntil(due_at.min(self.stale_at))
            }
            _ => PhoneCardEndDecision::Send(attempts),
        }
    }
}

/// The attempts a start may take of each of its requests, or `None` when `budget` is too low to
/// start a card.
#[must_use]
pub fn start_attempts(budget: PhoneCardBudget) -> Option<PhoneCardAttempts> {
    PhoneCardAttempts::from_affordable(
        updates_beyond(budget, UPDATES_RESERVED) / PHONE_CARD_START_REQUESTS,
    )
}

fn updates_beyond(budget: PhoneCardBudget, reserved: u32) -> u32 {
    budget
        .updates_left()
        .map_or(u32::MAX, |left| left.saturating_sub(reserved))
}

/// What `run` does at `now`, with `budget` left after the earlier `sends`.
#[must_use]
pub fn decide(
    run: &PhoneCardRun,
    now: AgentTime,
    budget: PhoneCardBudget,
    sends: &PhoneCardSends,
) -> PhoneCardDecision {
    let until = run.until();
    let idle_at = run.ends_idle_at();
    if now >= until {
        return PhoneCardDecision::End(PhoneCardEndReason::Expired);
    }
    if idle_at.is_some_and(|idle_at| now >= idle_at) {
        return PhoneCardDecision::End(PhoneCardEndReason::Idle);
    }
    let ends_at = idle_at.map_or(until, |idle_at| idle_at.min(until));
    let counts = run.observed.counts;
    if counts == run.shown {
        return PhoneCardDecision::WaitUntil(ends_at);
    }
    let Some(attempts) =
        PhoneCardAttempts::from_affordable(updates_beyond(budget, UPDATES_RESERVED))
    else {
        return PhoneCardDecision::End(PhoneCardEndReason::BudgetSpent);
    };
    let spacing = if counts.needs_owner_more_than(run.shown) {
        SEND_SPACING_NEEDS_OWNER
    } else {
        SEND_SPACING
    };
    let due_at = [sends.room_at(), sends.rate_limited_until, run.backoff.until]
        .into_iter()
        .flatten()
        .fold(run.shown_at.saturating_add(spacing), AgentTime::max);
    if due_at <= now {
        PhoneCardDecision::Send {
            card: PhoneCard::new(counts),
            attempts,
        }
    } else {
        PhoneCardDecision::WaitUntil(due_at.min(ends_at))
    }
}

#[cfg(test)]
mod tests;
