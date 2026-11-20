//! When a terminal stream writes the output it has read, under its client's cadence.

use mimux_wire::terminal::TerminalOutputCadence;
use tokio::time::{Duration, Instant};

/// Output this soon after input is likely its echo, which goes out at once under any cadence.
const INPUT_ECHO_WINDOW: Duration = Duration::from_secs(1);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum OutputRelease {
    Now,
    At(Instant),
}

pub(super) struct OutputPacing {
    cadence: Option<TerminalOutputCadence>,
    output_last_at: Option<Instant>,
}

impl OutputPacing {
    pub(super) const fn new(cadence: Option<TerminalOutputCadence>) -> Self {
        Self {
            cadence,
            output_last_at: None,
        }
    }

    /// When output read at `now` goes out: at once without a cadence, after recent input, or
    /// after a quiet period at least as long as the cadence's interval; otherwise once that
    /// interval has passed since the last output frame.
    pub(super) fn release(&self, now: Instant, input_last_at: Option<Instant>) -> OutputRelease {
        let (Some(cadence), Some(output_last_at)) = (self.cadence, self.output_last_at) else {
            return OutputRelease::Now;
        };
        if input_last_at
            .is_some_and(|input| now.saturating_duration_since(input) < INPUT_ECHO_WINDOW)
        {
            return OutputRelease::Now;
        }
        let due = output_last_at + cadence.interval();
        if now >= due {
            OutputRelease::Now
        } else {
            OutputRelease::At(due)
        }
    }

    pub(super) fn record_output(&mut self, at: Instant) {
        self.output_last_at = Some(at);
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "test fixtures")]
mod tests {
    use super::*;

    fn cadence_250_ms() -> TerminalOutputCadence {
        TerminalOutputCadence::try_from_interval_ms(250).unwrap()
    }

    fn after(start: Instant, ms: u64) -> Instant {
        start + Duration::from_millis(ms)
    }

    #[test]
    fn output_without_a_cadence_goes_out_at_once() {
        let start = Instant::now();
        let mut pacing = OutputPacing::new(None);
        pacing.record_output(start);

        assert_eq!(pacing.release(after(start, 10), None), OutputRelease::Now);
    }

    #[test]
    fn first_output_and_output_after_a_quiet_period_go_out_at_once() {
        let start = Instant::now();
        let mut pacing = OutputPacing::new(Some(cadence_250_ms()));
        assert_eq!(pacing.release(start, None), OutputRelease::Now);

        pacing.record_output(start);

        assert_eq!(pacing.release(after(start, 250), None), OutputRelease::Now);
        assert_eq!(
            pacing.release(after(start, 4_000), None),
            OutputRelease::Now
        );
    }

    #[test]
    fn idle_output_waits_for_the_cadence_since_the_last_frame() {
        let start = Instant::now();
        let mut pacing = OutputPacing::new(Some(cadence_250_ms()));
        pacing.record_output(start);

        for read_ms in [1, 100, 249] {
            assert_eq!(
                pacing.release(after(start, read_ms), None),
                OutputRelease::At(after(start, 250))
            );
        }
    }

    #[test]
    fn output_within_a_second_of_input_goes_out_at_once() {
        let start = Instant::now();
        let mut pacing = OutputPacing::new(Some(cadence_250_ms()));
        pacing.record_output(after(start, 1_000));

        assert_eq!(
            pacing.release(after(start, 1_010), Some(after(start, 1_005))),
            OutputRelease::Now
        );
        assert_eq!(
            pacing.release(after(start, 1_100), Some(after(start, 101))),
            OutputRelease::Now
        );
        assert_eq!(
            pacing.release(after(start, 1_100), Some(after(start, 100))),
            OutputRelease::At(after(start, 1_250))
        );
    }
}
