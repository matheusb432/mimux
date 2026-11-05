//! Resume probe deadlines from measured round trips.

use crate::{
    Millis,
    limits::{
        RESUME_PROBE_ROUND_TRIPS, RESUME_PROBE_TIMEOUT_MAX_MS, RESUME_PROBE_TIMEOUT_MIN_MS,
        RESUME_PROBE_TIMEOUT_UNMEASURED_MS,
    },
};

/// A smoothed round-trip time from acknowledged resume probes, as TCP smooths its samples.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct RoundTripEstimate {
    smoothed_ms: Option<Millis>,
}

impl RoundTripEstimate {
    pub fn record_sample(&mut self, round_trip_ms: Millis) {
        let sample = round_trip_ms.min(RESUME_PROBE_TIMEOUT_MAX_MS);
        self.smoothed_ms = Some(match self.smoothed_ms {
            None => sample,
            Some(smoothed) => (smoothed.saturating_mul(7).saturating_add(sample)) / 8,
        });
    }

    /// Records an unanswered probe. Its reply never arrives on a replaced stream, so without
    /// backing off a link that slowed down would keep missing a deadline tuned for a faster one.
    pub fn record_timeout(&mut self) {
        let backed_off = self
            .probe_timeout_ms()
            .saturating_mul(2)
            .div_ceil(RESUME_PROBE_ROUND_TRIPS);
        self.smoothed_ms = Some(backed_off.min(RESUME_PROBE_TIMEOUT_MAX_MS));
    }

    #[must_use]
    pub fn probe_timeout_ms(&self) -> Millis {
        self.smoothed_ms
            .map_or(RESUME_PROBE_TIMEOUT_UNMEASURED_MS, |smoothed| {
                smoothed
                    .saturating_mul(RESUME_PROBE_ROUND_TRIPS)
                    .clamp(RESUME_PROBE_TIMEOUT_MIN_MS, RESUME_PROBE_TIMEOUT_MAX_MS)
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_unmeasured_link_waits_longer_than_a_cellular_round_trip() {
        assert_eq!(
            RoundTripEstimate::default().probe_timeout_ms(),
            RESUME_PROBE_TIMEOUT_UNMEASURED_MS
        );
    }

    #[test]
    fn measured_round_trips_set_a_clamped_deadline() {
        let mut fast = RoundTripEstimate::default();
        fast.record_sample(5);
        assert_eq!(fast.probe_timeout_ms(), RESUME_PROBE_TIMEOUT_MIN_MS);

        let mut cellular = RoundTripEstimate::default();
        cellular.record_sample(200);
        assert_eq!(cellular.probe_timeout_ms(), 600);

        let mut stalled = RoundTripEstimate::default();
        stalled.record_sample(10_000);
        assert_eq!(stalled.probe_timeout_ms(), RESUME_PROBE_TIMEOUT_MAX_MS);
    }

    #[test]
    fn samples_are_smoothed() {
        let mut estimate = RoundTripEstimate::default();
        estimate.record_sample(100);
        estimate.record_sample(900);

        assert_eq!(estimate.probe_timeout_ms(), 600);
    }

    #[test]
    fn unanswered_probes_back_off_until_the_maximum() {
        let mut estimate = RoundTripEstimate::default();
        estimate.record_sample(10);
        let mut previous = estimate.probe_timeout_ms();
        for _ in 0..8 {
            estimate.record_timeout();
            let next = estimate.probe_timeout_ms();
            assert!(next > previous || next == RESUME_PROBE_TIMEOUT_MAX_MS);
            previous = next;
        }
        assert_eq!(previous, RESUME_PROBE_TIMEOUT_MAX_MS);
    }
}
