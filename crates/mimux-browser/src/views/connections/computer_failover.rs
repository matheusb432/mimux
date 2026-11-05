//! Which paired computer the app calls when the one it would use stops answering.
//!
//! The app keeps the computer chosen in Connections as its preference. It moves to another
//! paired computer only after its current one fails checks for a sustained period and the other
//! one answers, and it never leaves a computer that answers.

use mimux_models::connections::ConnectionOrigin;
use mimux_transport::Millis;

/// Bounds one authentication check, matching the authentication gate's request deadline.
pub(crate) const COMPUTER_CHECK_TIMEOUT_MS: u32 = 4_000;
/// How long a launch waits for its first computer before using another one that already answered.
pub(crate) const LAUNCH_FIRST_COMPUTER_GRACE_MS: u32 = 2_000;
/// The interval between checks of a computer that answers while the page is visible.
const CHECK_INTERVAL_MS: Millis = 5_000;
/// The interval while a stream session to the computer is open, whose closing reports a loss
/// sooner than checks would.
const CHECK_INTERVAL_STREAMING_MS: Millis = 30_000;
/// The delay before rechecking a computer whose last check failed.
const RECHECK_DELAY_MS: Millis = 2_000;
const OUTAGE_RECHECK_DELAY_MAX_MS: Millis = 30_000;
/// Failed checks spanning this long confirm an outage, so a computer restarting its server keeps
/// the app.
const OUTAGE_DURATION_MIN_MS: Millis = 8_000;
const OUTAGE_FAILED_CHECKS_MIN: u32 = 2;
/// The interval between checks of the preferred computer while the app uses another one.
pub(crate) const PREFERRED_CHECK_INTERVAL_MS: Millis = 15_000;

/// What one computer's authentication check showed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ComputerProbe {
    Pending,
    /// The computer answered and recognized this app.
    Paired,
    /// The computer answered without recognizing this app.
    Unpaired,
    /// The check failed or timed out.
    Unreachable,
}

impl ComputerProbe {
    pub(crate) const fn answered(self) -> bool {
        matches!(self, Self::Paired | Self::Unpaired)
    }
}

/// The computers an app may call, in the order it tries them: the computer it would use, the
/// preferred computer, then the others in Connections order.
#[derive(Clone, Debug)]
pub(crate) struct ComputerCandidates {
    candidates: Vec<ComputerCandidate>,
}

#[derive(Clone, Debug)]
struct ComputerCandidate {
    origin: ConnectionOrigin,
    preferred: bool,
    probe: ComputerProbe,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum ComputerChoice<'a> {
    /// A computer tried earlier may still answer.
    Wait,
    Use(&'a ConnectionOrigin),
}

impl ComputerCandidates {
    pub(crate) fn new<'a>(
        first: &'a ConnectionOrigin,
        preferred: &'a ConnectionOrigin,
        computers: impl IntoIterator<Item = &'a ConnectionOrigin>,
    ) -> Self {
        let mut candidates: Vec<ComputerCandidate> = Vec::new();
        for origin in [first, preferred].into_iter().chain(computers) {
            if candidates
                .iter()
                .any(|candidate| candidate.origin == *origin)
            {
                continue;
            }
            candidates.push(ComputerCandidate {
                origin: origin.clone(),
                preferred: origin == preferred,
                probe: ComputerProbe::Pending,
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
            .filter(|candidate| candidate.probe == ComputerProbe::Pending)
            .map(|candidate| &candidate.origin)
    }

    pub(crate) fn probe(&self, origin: &ConnectionOrigin) -> ComputerProbe {
        self.candidates
            .iter()
            .find(|candidate| candidate.origin == *origin)
            .map_or(ComputerProbe::Pending, |candidate| candidate.probe)
    }

    pub(crate) fn record(&mut self, origin: &ConnectionOrigin, probe: ComputerProbe) {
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
            if candidate.probe == ComputerProbe::Pending {
                candidate.probe = ComputerProbe::Unreachable;
            }
        }
    }

    /// Chooses the first computer, in order, that answered and recognized this app; the preferred
    /// computer also counts when it answered without recognizing it, so the app offers pairing.
    /// Until `first_grace_elapsed`, only the first computer may be chosen. When none answered, the
    /// app stays on the first computer.
    pub(crate) fn choose(&self, first_grace_elapsed: bool) -> ComputerChoice<'_> {
        for (index, candidate) in self.candidates.iter().enumerate() {
            match candidate.probe {
                ComputerProbe::Paired => return ComputerChoice::Use(&candidate.origin),
                ComputerProbe::Unpaired if candidate.preferred => {
                    return ComputerChoice::Use(&candidate.origin);
                }
                ComputerProbe::Pending if index > 0 || !first_grace_elapsed => {
                    return ComputerChoice::Wait;
                }
                ComputerProbe::Pending | ComputerProbe::Unpaired | ComputerProbe::Unreachable => {}
            }
        }
        if self.candidates[0].probe == ComputerProbe::Pending {
            return ComputerChoice::Wait;
        }
        ComputerChoice::Use(self.first())
    }
}

/// One completed authentication check of the computer the app calls.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ComputerCheck {
    pub(crate) probe: ComputerProbe,
    pub(crate) started_at: Millis,
    pub(crate) finished_at: Millis,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ReachabilityVerdict {
    Answering,
    /// Recent checks failed, but not for long enough to leave the computer.
    Doubtful,
    Unreachable,
}

/// Tracks whether the computer the app calls still answers, so a brief failure cannot move the
/// app to another computer.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct ComputerReachability {
    failed_checks: u32,
    failing_since: Option<Millis>,
    outage: bool,
}

impl ComputerReachability {
    /// Starts from a launch where no computer answered, so that outage needs no confirmation.
    pub(crate) const fn unreachable() -> Self {
        Self {
            failed_checks: OUTAGE_FAILED_CHECKS_MIN - 1,
            failing_since: None,
            outage: true,
        }
    }

    pub(crate) fn record(&mut self, check: ComputerCheck) -> ReachabilityVerdict {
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

    /// Checks an answering computer periodically, and rarely while `streaming` to it, a doubtful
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

    fn candidates(probes: &[(&str, ComputerProbe)], preferred: &str) -> ComputerCandidates {
        let origins = probes
            .iter()
            .map(|(name, _)| origin(name))
            .collect::<Vec<_>>();
        let mut candidates = ComputerCandidates::new(&origins[0], &origin(preferred), &origins);
        for (name, probe) in probes {
            candidates.record(&origin(name), *probe);
        }
        candidates
    }

    fn chosen(candidates: &ComputerCandidates, first_grace_elapsed: bool) -> Option<String> {
        match candidates.choose(first_grace_elapsed) {
            ComputerChoice::Wait => None,
            ComputerChoice::Use(origin) => Some(origin.as_str().to_owned()),
        }
    }

    fn named(name: &str) -> String {
        origin(name).as_str().to_owned()
    }

    use ComputerProbe::{Paired, Pending, Unpaired, Unreachable};

    #[test]
    fn candidates_try_the_current_then_preferred_then_other_computers_once() {
        let order = ComputerCandidates::new(
            &origin("laptop"),
            &origin("desktop"),
            &[origin("desktop"), origin("laptop"), origin("rig")],
        );
        assert_eq!(
            order.unchecked().cloned().collect::<Vec<_>>(),
            [origin("laptop"), origin("desktop"), origin("rig")]
        );
    }

    #[test]
    fn an_answering_first_computer_is_kept_without_waiting_for_others() {
        let launch = candidates(&[("desktop", Paired), ("laptop", Pending)], "desktop");
        assert_eq!(chosen(&launch, false), Some(named("desktop")));
        let unpaired = candidates(&[("desktop", Unpaired), ("laptop", Paired)], "desktop");
        assert_eq!(chosen(&unpaired, true), Some(named("desktop")));
    }

    #[test]
    fn another_computer_is_chosen_only_after_the_first_fails_or_its_grace_ends() {
        let pending = candidates(&[("desktop", Pending), ("laptop", Paired)], "desktop");
        assert_eq!(chosen(&pending, false), None);
        assert_eq!(chosen(&pending, true), Some(named("laptop")));
        let failed = candidates(&[("desktop", Unreachable), ("laptop", Paired)], "desktop");
        assert_eq!(chosen(&failed, false), Some(named("laptop")));
    }

    #[test]
    fn other_computers_are_chosen_in_order_and_must_recognize_this_app() {
        let earlier_pending = candidates(
            &[
                ("desktop", Unreachable),
                ("laptop", Pending),
                ("rig", Paired),
            ],
            "desktop",
        );
        assert_eq!(chosen(&earlier_pending, true), None);
        let earlier_unpaired = candidates(
            &[
                ("desktop", Unreachable),
                ("laptop", Unpaired),
                ("rig", Paired),
            ],
            "desktop",
        );
        assert_eq!(chosen(&earlier_unpaired, true), Some(named("rig")));
    }

    #[test]
    fn a_fallback_that_forgot_this_app_yields_to_the_preferred_computer() {
        let launch = candidates(&[("laptop", Unpaired), ("desktop", Unpaired)], "desktop");
        assert_eq!(chosen(&launch, false), Some(named("desktop")));
    }

    #[test]
    fn without_any_answer_the_app_waits_for_the_first_then_stays_on_it() {
        let slow_first = candidates(&[("desktop", Pending), ("laptop", Unreachable)], "desktop");
        assert_eq!(chosen(&slow_first, true), None);
        let silent = candidates(
            &[("laptop", Unreachable), ("desktop", Unreachable)],
            "desktop",
        );
        assert_eq!(chosen(&silent, true), Some(named("laptop")));
    }

    fn check(probe: ComputerProbe, started_at: Millis, finished_at: Millis) -> ComputerCheck {
        ComputerCheck {
            probe,
            started_at,
            finished_at,
        }
    }

    #[test]
    fn an_outage_needs_repeated_failures_spanning_a_server_restart() {
        let mut reachability = ComputerReachability::default();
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
    fn an_open_stream_session_spaces_out_checks_of_an_answering_computer_only() {
        let mut reachability = ComputerReachability::default();
        assert_eq!(
            reachability.next_check_delay(true),
            CHECK_INTERVAL_STREAMING_MS
        );
        reachability.record(check(Unreachable, 0, 100));
        assert_eq!(reachability.next_check_delay(true), RECHECK_DELAY_MS);
        reachability.record(check(Paired, 2_100, 2_200));
        assert_eq!(
            reachability.next_check_delay(true),
            CHECK_INTERVAL_STREAMING_MS
        );
        assert_eq!(reachability.next_check_delay(false), CHECK_INTERVAL_MS);
    }

    #[test]
    fn timed_out_checks_confirm_a_powered_off_computer_within_two_checks() {
        let mut reachability = ComputerReachability::default();
        let timeout = Millis::from(COMPUTER_CHECK_TIMEOUT_MS);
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
    fn outage_rechecks_back_off_to_a_bound() {
        let mut reachability = ComputerReachability::unreachable();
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
