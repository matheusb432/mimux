//! When a host's watcher acts on a sign of life: at once, and again only after a spacing that
//! doubles each time an attempt a sign brought found the host still not answering, so a sign that
//! is itself wrong, such as a stale Tailscale report, or a host that flaps, settles at the longest
//! wait between attempts. A sign that arrives while the spacing is closed is held until it opens.

use std::time::{Duration, Instant};

use crate::retry_delay::RetryDelay;

/// The spacing between attempts that signs of life bring to one host, and the sign it holds back.
#[derive(Debug)]
pub(super) struct SignOfLifeSpacing {
    delays: RetryDelay,
    closed_until: Option<Instant>,
    held: bool,
}

impl SignOfLifeSpacing {
    pub(super) const fn new(spacing_min: Duration, spacing_max: Duration) -> Self {
        Self {
            delays: RetryDelay::new(spacing_min, spacing_max),
            closed_until: None,
            held: false,
        }
    }

    /// Holds a sign of life that arrived until it brings an attempt.
    pub(super) const fn hold(&mut self) {
        self.held = true;
    }

    /// Whether a sign of life waits to bring an attempt.
    pub(super) const fn holds(&self) -> bool {
        self.held
    }

    /// When the spacing opens; `None` while it is open.
    pub(super) const fn opens_at(&self) -> Option<Instant> {
        self.closed_until
    }

    /// Whether the held sign of life brings an attempt at `now`, which ends its hold.
    pub(super) fn take(&mut self, now: Instant) -> bool {
        let due = self.held && self.closed_until.is_none_or(|until| now >= until);
        if due {
            self.held = false;
        }
        due
    }

    /// Records that the host answered an attempt, whatever brought it, so a held sign of life
    /// needs no attempt and the next one is acted on at once.
    pub(super) fn answered(&mut self) {
        self.delays.after(true);
        self.closed_until = None;
        self.held = false;
    }

    /// Records that an attempt a sign of life brought, started at `started`, found the host still
    /// not answering.
    pub(super) fn failed(&mut self, started: Instant) {
        self.closed_until = Some(started + self.delays.after(false));
    }
}

/// Resolves once a spacing that opens at `opens_at` is open, at once for one already open.
pub(super) async fn spacing_opens(opens_at: Option<Instant>) {
    if let Some(opens_at) = opens_at {
        tokio::time::sleep_until(opens_at.into()).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signs_of_life_that_bring_no_answer_are_acted_on_less_often_down_to_the_cap() {
        let seconds = Duration::from_secs;
        let start = Instant::now();
        let mut spacing = SignOfLifeSpacing::new(seconds(3), seconds(120));
        spacing.hold();
        assert!(spacing.take(start), "the first sign is acted on at once");
        let mut attempted_at = start;
        let mut waits = Vec::new();
        for _ in 0..8 {
            spacing.failed(attempted_at);
            spacing.hold();
            let next = (1..=200)
                .map(|elapsed| attempted_at + seconds(elapsed))
                .find(|at| spacing.opens_at().is_none_or(|opens| *at >= opens))
                .unwrap();
            assert!(!spacing.take(next.checked_sub(seconds(1)).unwrap()));
            assert!(spacing.take(next));
            waits.push(next.duration_since(attempted_at).as_secs());
            attempted_at = next;
        }
        assert_eq!(waits, [3, 6, 12, 24, 48, 96, 120, 120]);
    }

    #[test]
    fn a_sign_of_life_within_the_spacing_is_held_until_it_opens_then_acted_on_once() {
        let seconds = Duration::from_secs;
        let start = Instant::now();
        let mut spacing = SignOfLifeSpacing::new(seconds(3), seconds(120));
        assert!(!spacing.take(start), "no attempt without a sign");
        spacing.failed(start);
        spacing.hold();
        assert!(!spacing.take(start + seconds(1)));
        assert!(spacing.holds(), "a sign within the spacing is kept");
        assert_eq!(spacing.opens_at(), Some(start + seconds(3)));
        assert!(spacing.take(start + seconds(3)));
        assert!(!spacing.holds());
        assert!(
            !spacing.take(start + seconds(4)),
            "one sign brings one attempt"
        );
    }

    #[test]
    fn an_answer_lets_the_next_sign_of_life_act_at_once_and_from_the_shortest_spacing() {
        let seconds = Duration::from_secs;
        let start = Instant::now();
        let mut spacing = SignOfLifeSpacing::new(seconds(3), seconds(120));
        spacing.failed(start);
        spacing.failed(start + seconds(3));
        spacing.hold();
        assert!(!spacing.take(start + seconds(4)));
        spacing.answered();
        assert!(
            !spacing.holds(),
            "a host that answered needs no attempt for a held sign"
        );
        spacing.hold();
        assert!(spacing.take(start + seconds(4)));
        spacing.failed(start + seconds(4));
        spacing.hold();
        assert!(!spacing.take(start + seconds(6)));
        assert!(spacing.take(start + seconds(7)));
    }
}
