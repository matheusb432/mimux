use std::time::Duration;

use thiserror::Error;

/// How often a terminal stream may write output that follows neither input nor a quiet period,
/// as a client on a costly network asks for it: the stream holds such output until this interval
/// has passed since its last frame and writes it as one frame.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TerminalOutputCadence {
    interval_ms: u32,
}

impl TerminalOutputCadence {
    pub const INTERVAL_MS_MIN: u32 = 50;
    pub const INTERVAL_MS_MAX: u32 = 1_000;

    pub const fn try_from_interval_ms(
        interval_ms: u32,
    ) -> Result<Self, TerminalOutputCadenceError> {
        if interval_ms < Self::INTERVAL_MS_MIN || interval_ms > Self::INTERVAL_MS_MAX {
            return Err(TerminalOutputCadenceError { interval_ms });
        }
        Ok(Self { interval_ms })
    }

    /// The supported cadence nearest `interval_ms`, for a peer that may ask outside the range.
    #[must_use]
    pub const fn from_interval_ms_clamped(interval_ms: u32) -> Self {
        let interval_ms = if interval_ms < Self::INTERVAL_MS_MIN {
            Self::INTERVAL_MS_MIN
        } else if interval_ms > Self::INTERVAL_MS_MAX {
            Self::INTERVAL_MS_MAX
        } else {
            interval_ms
        };
        Self { interval_ms }
    }

    #[must_use]
    pub const fn interval_ms(self) -> u32 {
        self.interval_ms
    }

    #[must_use]
    pub fn interval(self) -> Duration {
        Duration::from_millis(u64::from(self.interval_ms))
    }
}

#[derive(Clone, Copy, Debug, Eq, Error, PartialEq)]
#[error(
    "terminal output cadence of {interval_ms} ms is outside {min}..={max} ms",
    min = TerminalOutputCadence::INTERVAL_MS_MIN,
    max = TerminalOutputCadence::INTERVAL_MS_MAX
)]
pub struct TerminalOutputCadenceError {
    interval_ms: u32,
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "test assertions")]
mod tests {
    use super::*;

    #[test]
    fn cadence_intervals_are_bounded() {
        for interval_ms in [
            TerminalOutputCadence::INTERVAL_MS_MIN,
            250,
            TerminalOutputCadence::INTERVAL_MS_MAX,
        ] {
            assert_eq!(
                TerminalOutputCadence::try_from_interval_ms(interval_ms)
                    .unwrap()
                    .interval(),
                Duration::from_millis(u64::from(interval_ms))
            );
        }
        for interval_ms in [
            0,
            TerminalOutputCadence::INTERVAL_MS_MIN - 1,
            TerminalOutputCadence::INTERVAL_MS_MAX + 1,
            u32::MAX,
        ] {
            assert_eq!(
                TerminalOutputCadence::try_from_interval_ms(interval_ms),
                Err(TerminalOutputCadenceError { interval_ms })
            );
        }
    }

    #[test]
    fn clamped_cadences_take_the_nearest_supported_interval() {
        for (asked_ms, interval_ms) in [
            (0, TerminalOutputCadence::INTERVAL_MS_MIN),
            (250, 250),
            (u32::MAX, TerminalOutputCadence::INTERVAL_MS_MAX),
        ] {
            assert_eq!(
                TerminalOutputCadence::from_interval_ms_clamped(asked_ms).interval_ms(),
                interval_ms
            );
        }
    }
}
