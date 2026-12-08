//! Which box the app calls, and when it moves to another one.
//!
//! Every box of the workspace serves the same workspace, so the app has no preferred box: it keeps
//! the one it calls while that one answers, so an unstable box cannot move it back and forth, and
//! moves to another that recognizes it only after its own failed checks for longer than a server
//! restart takes.

use mimux_models::connections::ConnectionOrigin;
use mimux_transport::Millis;

/// Bounds one authentication check, matching the authentication gate's request deadline.
pub(crate) const BOX_CHECK_TIMEOUT_MS: u32 = 4_000;
/// How long a launch waits for the box it called last before using another one that answered.
pub(crate) const LAUNCH_FIRST_BOX_GRACE_MS: u32 = 2_000;
/// The interval between checks of the box the app calls while it answers and the page is visible.
const CHECK_INTERVAL_MS: Millis = 5_000;
/// The interval while a stream session to the box is open. The session's heartbeat closes it within
/// seconds of the box going silent, which ends the wait, so this bounds only what the session
/// cannot tell, such as a box whose server predates heartbeats.
const CHECK_INTERVAL_STREAMING_MS: Millis = 30_000;
/// The delay before rechecking a box whose last check failed.
const RECHECK_DELAY_MS: Millis = 2_000;
const OUTAGE_RECHECK_DELAY_MAX_MS: Millis = 30_000;
/// Failed checks spanning this long confirm an outage, so a box restarting its server keeps the
/// app.
const OUTAGE_DURATION_MIN_MS: Millis = 8_000;
const OUTAGE_FAILED_CHECKS_MIN: u32 = 2;
/// The interval between checks of the other boxes while one the app left is off, which tells the
/// status when it answers again.
pub(crate) const LEFT_BOX_CHECK_INTERVAL_MS: Millis = 15_000;

/// What one box's authentication check showed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BoxProbe {
    Pending,
    /// The box answered and recognized this app.
    Paired,
    /// The box answered without recognizing this app.
    Unpaired,
    /// The box recognized this app but holds it locked until it unlocks, so the app does not
    /// move there.
    Locked,
    /// The check failed or timed out.
    Unreachable,
}

impl BoxProbe {
    pub(crate) const fn answered(self) -> bool {
        matches!(self, Self::Paired | Self::Unpaired | Self::Locked)
    }
}

/// The boxes an app may call, in the order it tries them: the box it calls now, the page's box,
/// then the others in the order the app learned them.
#[derive(Clone, Debug)]
pub(crate) struct GatewayCandidates {
    candidates: Vec<GatewayCandidate>,
}

#[derive(Clone, Debug)]
struct GatewayCandidate {
    origin: ConnectionOrigin,
    /// Served the page, so it pairs this app when no box recognizes it.
    page: bool,
    probe: BoxProbe,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum GatewayChoice<'a> {
    /// A box tried earlier may still answer.
    Wait,
    Use(&'a ConnectionOrigin),
}

impl GatewayCandidates {
    pub(crate) fn new<'a>(
        first: &'a ConnectionOrigin,
        page: &'a ConnectionOrigin,
        boxes: impl IntoIterator<Item = &'a ConnectionOrigin>,
    ) -> Self {
        let mut candidates: Vec<GatewayCandidate> = Vec::new();
        for origin in [first, page].into_iter().chain(boxes) {
            if candidates
                .iter()
                .any(|candidate| candidate.origin == *origin)
            {
                continue;
            }
            candidates.push(GatewayCandidate {
                origin: origin.clone(),
                page: origin == page,
                probe: BoxProbe::Pending,
            });
        }
        Self { candidates }
    }

    pub(crate) fn first(&self) -> &ConnectionOrigin {
        &self.candidates[0].origin
    }

    /// The candidates whose check has not completed.
    pub(crate) fn unchecked(&self) -> impl Iterator<Item = &ConnectionOrigin> {
        self.candidates
            .iter()
            .filter(|candidate| candidate.probe == BoxProbe::Pending)
            .map(|candidate| &candidate.origin)
    }

    pub(crate) fn record(&mut self, origin: &ConnectionOrigin, probe: BoxProbe) {
        if let Some(candidate) = self
            .candidates
            .iter_mut()
            .find(|candidate| candidate.origin == *origin)
        {
            candidate.probe = probe;
        }
    }

    /// Counts candidates whose check can no longer complete as unreachable.
    pub(crate) fn give_up_pending(&mut self) {
        for candidate in &mut self.candidates {
            if candidate.probe == BoxProbe::Pending {
                candidate.probe = BoxProbe::Unreachable;
            }
        }
    }

    /// Chooses the first box, in order, that answered and recognized this app; the page's box
    /// also counts when it answered without recognizing it, so the app offers pairing there.
    /// Until `first_grace_elapsed`, only the first box may be chosen. When none answered, the app
    /// stays on the first box.
    pub(crate) fn choose(&self, first_grace_elapsed: bool) -> GatewayChoice<'_> {
        for (index, candidate) in self.candidates.iter().enumerate() {
            match candidate.probe {
                BoxProbe::Paired => return GatewayChoice::Use(&candidate.origin),
                BoxProbe::Unpaired if candidate.page => {
                    return GatewayChoice::Use(&candidate.origin);
                }
                BoxProbe::Pending if index > 0 || !first_grace_elapsed => {
                    return GatewayChoice::Wait;
                }
                BoxProbe::Pending
                | BoxProbe::Unpaired
                | BoxProbe::Locked
                | BoxProbe::Unreachable => {}
            }
        }
        if self.candidates[0].probe == BoxProbe::Pending {
            return GatewayChoice::Wait;
        }
        GatewayChoice::Use(self.first())
    }
}

/// One completed authentication check of the box the app calls.
#[derive(Clone, Copy, Debug)]
pub(crate) struct GatewayCheck {
    pub(crate) probe: BoxProbe,
    pub(crate) started_at: Millis,
    pub(crate) finished_at: Millis,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ReachabilityVerdict {
    Answering,
    /// Recent checks failed, but not for long enough to leave the box.
    Doubtful,
    Unreachable,
}

/// Tracks whether the box the app calls still answers, so a brief failure cannot move the app to
/// another box.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct GatewayReachability {
    failed_checks: u32,
    failing_since: Option<Millis>,
    outage: bool,
}

impl GatewayReachability {
    /// Starts from a launch where no box answered, so that outage needs no confirmation.
    pub(crate) const fn unreachable() -> Self {
        Self {
            failed_checks: OUTAGE_FAILED_CHECKS_MIN - 1,
            failing_since: None,
            outage: true,
        }
    }

    pub(crate) fn record(&mut self, check: GatewayCheck) -> ReachabilityVerdict {
        if check.probe.answered() {
            *self = Self::default();
            return ReachabilityVerdict::Answering;
        }
        self.failed_checks = self.failed_checks.saturating_add(1);
        let failing_since = *self.failing_since.get_or_insert(check.started_at);
        self.outage = self.outage
            || (self.failed_checks >= OUTAGE_FAILED_CHECKS_MIN
                && check.finished_at.saturating_sub(failing_since) >= OUTAGE_DURATION_MIN_MS);
        if self.outage {
            ReachabilityVerdict::Unreachable
        } else {
            ReachabilityVerdict::Doubtful
        }
    }

    /// Holds the box as gone at once, without the checks that confirm an outage, because it said
    /// it is going to sleep or shutting down as it closed its connection at `at`.
    pub(crate) const fn record_announced_away(&mut self, at: Millis) -> ReachabilityVerdict {
        self.failed_checks = OUTAGE_FAILED_CHECKS_MIN;
        self.failing_since = Some(at);
        self.outage = true;
        ReachabilityVerdict::Unreachable
    }

    /// Whether an open stream session to the box shows that it answers in place of a check: only
    /// while its last check found it answering, since a doubtful box needs checks to confirm an
    /// outage.
    pub(crate) const fn trusts_stream_session(&self) -> bool {
        self.failed_checks == 0
    }

    /// Checks an answering box periodically, less often while `streaming` to it, a doubtful
    /// one soon, and an unreachable one with a bounded backoff.
    pub(crate) fn next_check_delay(&self, streaming: bool) -> Millis {
        if self.failed_checks == 0 {
            return if streaming {
                CHECK_INTERVAL_STREAMING_MS
            } else {
                CHECK_INTERVAL_MS
            };
        }
        let outage_checks = self
            .failed_checks
            .saturating_sub(OUTAGE_FAILED_CHECKS_MIN)
            .min(8);
        let delay = if self.outage {
            RECHECK_DELAY_MS.saturating_mul(1 << outage_checks)
        } else {
            RECHECK_DELAY_MS
        };
        delay.min(OUTAGE_RECHECK_DELAY_MAX_MS)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn origin(name: &str) -> ConnectionOrigin {
        ConnectionOrigin::parse(&format!("https://{name}.example.ts.net")).unwrap()
    }

    fn candidates(probes: &[(&str, BoxProbe)], page: &str) -> GatewayCandidates {
        let origins = probes
            .iter()
            .map(|(name, _)| origin(name))
            .collect::<Vec<_>>();
        let mut candidates = GatewayCandidates::new(&origins[0], &origin(page), &origins);
        for (name, probe) in probes {
            candidates.record(&origin(name), *probe);
        }
        candidates
    }

    fn chosen(candidates: &GatewayCandidates, first_grace_elapsed: bool) -> Option<String> {
        match candidates.choose(first_grace_elapsed) {
            GatewayChoice::Wait => None,
            GatewayChoice::Use(origin) => Some(origin.as_str().to_owned()),
        }
    }

    fn named(name: &str) -> String {
        origin(name).as_str().to_owned()
    }

    use BoxProbe::{Locked, Paired, Pending, Unpaired, Unreachable};

    #[test]
    fn candidates_try_the_current_then_the_page_box_then_the_others_once() {
        let order = GatewayCandidates::new(
            &origin("gus"),
            &origin("tower"),
            &[origin("tower"), origin("gus"), origin("rig")],
        );
        assert_eq!(
            order.unchecked().cloned().collect::<Vec<_>>(),
            [origin("gus"), origin("tower"), origin("rig")]
        );
    }

    #[test]
    fn an_answering_box_is_kept_without_waiting_for_others() {
        let launch = candidates(&[("gus", Paired), ("tower", Pending)], "tower");
        assert_eq!(
            chosen(&launch, false),
            Some(named("gus")),
            "the app stays on a box that answers even when the page's box may answer too"
        );
    }

    #[test]
    fn another_box_is_chosen_only_after_the_first_fails_or_its_grace_ends() {
        let pending = candidates(&[("tower", Pending), ("gus", Paired)], "tower");
        assert_eq!(chosen(&pending, false), None);
        assert_eq!(chosen(&pending, true), Some(named("gus")));
        let failed = candidates(&[("tower", Unreachable), ("gus", Paired)], "tower");
        assert_eq!(chosen(&failed, false), Some(named("gus")));
    }

    #[test]
    fn other_boxes_are_chosen_in_order_and_must_recognize_this_app() {
        let earlier_pending = candidates(
            &[("tower", Unreachable), ("gus", Pending), ("rig", Paired)],
            "tower",
        );
        assert_eq!(chosen(&earlier_pending, true), None);
        let earlier_unpaired = candidates(
            &[("tower", Unreachable), ("gus", Unpaired), ("rig", Paired)],
            "tower",
        );
        assert_eq!(chosen(&earlier_unpaired, true), Some(named("rig")));
    }

    #[test]
    fn a_box_that_holds_this_app_locked_is_no_place_to_move_to() {
        let locked_other = candidates(
            &[("tower", Unreachable), ("gus", Locked), ("rig", Paired)],
            "tower",
        );
        assert_eq!(chosen(&locked_other, true), Some(named("rig")));
        let only_locked = candidates(&[("tower", Unreachable), ("gus", Locked)], "tower");
        assert_eq!(chosen(&only_locked, true), Some(named("tower")));
        assert!(Locked.answered());
    }

    #[test]
    fn without_a_box_that_recognizes_this_app_the_page_box_offers_pairing() {
        let revoked = candidates(&[("gus", Unpaired), ("tower", Unpaired)], "tower");
        assert_eq!(chosen(&revoked, false), Some(named("tower")));
    }

    #[test]
    fn without_any_answer_the_app_waits_for_the_first_then_stays_on_it() {
        let slow_first = candidates(&[("tower", Pending), ("gus", Unreachable)], "tower");
        assert_eq!(chosen(&slow_first, true), None);
        let silent = candidates(&[("gus", Unreachable), ("tower", Unreachable)], "tower");
        assert_eq!(chosen(&silent, true), Some(named("gus")));
    }

    fn check(probe: BoxProbe, started_at: Millis, finished_at: Millis) -> GatewayCheck {
        GatewayCheck {
            probe,
            started_at,
            finished_at,
        }
    }

    #[test]
    fn an_outage_needs_repeated_failures_spanning_a_server_restart() {
        let mut reachability = GatewayReachability::default();
        assert_eq!(reachability.next_check_delay(false), CHECK_INTERVAL_MS);
        assert_eq!(
            reachability.record(check(Unreachable, 0, 100)),
            ReachabilityVerdict::Doubtful
        );
        assert_eq!(reachability.next_check_delay(false), RECHECK_DELAY_MS);
        assert_eq!(
            reachability.record(check(Unreachable, 2_100, 2_200)),
            ReachabilityVerdict::Doubtful
        );
        assert_eq!(
            reachability.record(check(Paired, 4_200, 4_300)),
            ReachabilityVerdict::Answering
        );
        assert_eq!(reachability.next_check_delay(false), CHECK_INTERVAL_MS);
    }

    #[test]
    fn an_open_stream_session_spaces_out_checks_of_an_answering_box_only() {
        let mut reachability = GatewayReachability::default();
        assert_eq!(
            reachability.next_check_delay(true),
            CHECK_INTERVAL_STREAMING_MS
        );
        assert!(reachability.trusts_stream_session());
        reachability.record(check(Unreachable, 0, 100));
        assert_eq!(reachability.next_check_delay(true), RECHECK_DELAY_MS);
        assert!(!reachability.trusts_stream_session());
        reachability.record(check(Paired, 2_100, 2_200));
        assert!(reachability.trusts_stream_session());
        assert_eq!(
            reachability.next_check_delay(true),
            CHECK_INTERVAL_STREAMING_MS
        );
        assert_eq!(reachability.next_check_delay(false), CHECK_INTERVAL_MS);
    }

    #[test]
    fn timed_out_checks_confirm_a_powered_off_box_within_two_checks() {
        let mut reachability = GatewayReachability::default();
        let timeout = Millis::from(BOX_CHECK_TIMEOUT_MS);
        assert_eq!(
            reachability.record(check(Unreachable, 0, timeout)),
            ReachabilityVerdict::Doubtful
        );
        let restarted_at = timeout + RECHECK_DELAY_MS;
        assert_eq!(
            reachability.record(check(Unreachable, restarted_at, restarted_at + timeout)),
            ReachabilityVerdict::Unreachable
        );
    }

    #[test]
    fn a_box_that_announced_going_down_is_gone_at_once_and_a_plain_close_still_needs_checks() {
        let mut announced = GatewayReachability::default();
        assert_eq!(
            announced.record_announced_away(5_000),
            ReachabilityVerdict::Unreachable
        );
        assert!(!announced.trusts_stream_session());
        assert_eq!(
            announced.record(check(Unreachable, 6_000, 6_100)),
            ReachabilityVerdict::Unreachable,
            "a failed check keeps the outage"
        );
        assert_eq!(
            announced.record(check(Paired, 9_000, 9_100)),
            ReachabilityVerdict::Answering,
            "an answer ends it"
        );

        let mut closed = GatewayReachability::default();
        assert_eq!(
            closed.record(check(Unreachable, 5_000, 5_100)),
            ReachabilityVerdict::Doubtful,
            "a connection that only closed needs the outage confirmed"
        );
    }

    #[test]
    fn outage_rechecks_back_off_to_a_bound() {
        let mut reachability = GatewayReachability::unreachable();
        assert_eq!(reachability.next_check_delay(false), RECHECK_DELAY_MS);
        assert_eq!(
            reachability.record(check(Unreachable, 1_000, 1_100)),
            ReachabilityVerdict::Unreachable
        );
        let mut delays = vec![reachability.next_check_delay(false)];
        for index in 0..10 {
            let at = 70_000 + index * 1_000;
            reachability.record(check(Unreachable, at, at + 100));
            delays.push(reachability.next_check_delay(false));
        }
        assert_eq!(delays[..4], [2_000, 4_000, 8_000, 16_000]);
        assert!(
            delays
                .iter()
                .all(|delay| *delay <= OUTAGE_RECHECK_DELAY_MAX_MS)
        );
        assert_eq!(delays.last(), Some(&OUTAGE_RECHECK_DELAY_MAX_MS));
    }
}
