//! What a configured host announced about its power: that it is going to sleep, shutting down,
//! or awake again. The server that receives an announcement dates it by its own clock on arrival.

use std::time::Duration;

use thiserror::Error;

use super::{RemoteHostTime, RemoteHostUnavailableCause};

/// Why a host said it went to sleep.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum RemoteHostSleepReason {
    /// Its desktop suspended it after a stretch without input at its own keyboard.
    Idle,
    LidClosed,
    /// Someone asked for it, such as from the desktop's menu or with `systemctl suspend`.
    Requested,
    /// The host could not tell why.
    Unknown,
}

/// What a host said its shutdown ends in.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum RemoteHostShutdownKind {
    PowerOff,
    Reboot,
    Unknown,
}

/// A host going down, as it announced.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum RemoteHostPowerDown {
    Sleep(RemoteHostSleepReason),
    Shutdown(RemoteHostShutdownKind),
}

impl RemoteHostPowerDown {
    /// Why the host does not answer while this announcement holds.
    #[must_use]
    pub const fn cause(self) -> RemoteHostUnavailableCause {
        match self {
            Self::Sleep(reason) => RemoteHostUnavailableCause::WentToSleep { reason },
            Self::Shutdown(kind) => RemoteHostUnavailableCause::ShutDown { kind },
        }
    }
}

/// What a host announced about its power.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum RemoteHostPowerChangeKind {
    Down(RemoteHostPowerDown),
    /// The host resumed from sleep, or a shutdown it announced was cancelled.
    Woke,
}

/// A power change a host announced, dated when this server received it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RemoteHostPowerChange {
    pub kind: RemoteHostPowerChangeKind,
    pub at: RemoteHostTime,
}

/// The last sleep a host announced: when it went to sleep and, once it announced so, when it woke.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RemoteHostSleepRecord {
    slept_at: RemoteHostTime,
    woke_at: Option<RemoteHostTime>,
}

impl RemoteHostSleepRecord {
    /// A sleep that has not ended.
    #[must_use]
    pub const fn asleep(slept_at: RemoteHostTime) -> Self {
        Self {
            slept_at,
            woke_at: None,
        }
    }

    /// Checks that a host wakes no earlier than it went to sleep.
    pub fn try_new(
        slept_at: RemoteHostTime,
        woke_at: Option<RemoteHostTime>,
    ) -> Result<Self, RemoteHostSleepRecordError> {
        if woke_at.is_some_and(|woke_at| woke_at < slept_at) {
            return Err(RemoteHostSleepRecordError::WokeBeforeSleeping);
        }
        Ok(Self { slept_at, woke_at })
    }

    #[must_use]
    pub const fn slept_at(self) -> RemoteHostTime {
        self.slept_at
    }

    /// When the host announced it woke, or `None` while it has not.
    #[must_use]
    pub const fn woke_at(self) -> Option<RemoteHostTime> {
        self.woke_at
    }

    /// The sleep ended at `at`, or as it went to sleep when this clock went backwards; a sleep that
    /// already ended keeps its end.
    #[must_use]
    pub fn woke(self, at: RemoteHostTime) -> Self {
        Self {
            slept_at: self.slept_at,
            woke_at: Some(self.woke_at.unwrap_or_else(|| at.max(self.slept_at))),
        }
    }

    /// How long the host slept, once it woke.
    #[must_use]
    pub fn asleep_for(self) -> Option<Duration> {
        let woke_at = self.woke_at?;
        let millis = woke_at
            .unix_millis()
            .saturating_sub(self.slept_at.unix_millis());
        Some(Duration::from_millis(
            u64::try_from(millis).unwrap_or_default(),
        ))
    }
}

#[derive(Clone, Copy, Debug, Eq, Error, PartialEq)]
pub enum RemoteHostSleepRecordError {
    #[error("a remote host cannot wake before it went to sleep")]
    WokeBeforeSleeping,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn time(millis: i64) -> RemoteHostTime {
        RemoteHostTime::from_unix_millis(millis)
    }

    #[test]
    fn a_sleep_record_wakes_no_earlier_than_it_slept_and_keeps_its_first_wake() {
        assert_eq!(
            RemoteHostSleepRecord::try_new(time(10), Some(time(9))),
            Err(RemoteHostSleepRecordError::WokeBeforeSleeping)
        );
        assert!(RemoteHostSleepRecord::try_new(time(10), Some(time(10))).is_ok());
        let asleep = RemoteHostSleepRecord::asleep(time(1_000));
        assert_eq!(asleep.asleep_for(), None);
        let woke = asleep.woke(time(841_000));
        assert_eq!(woke.woke_at(), Some(time(841_000)));
        assert_eq!(woke.asleep_for(), Some(Duration::from_mins(14)));
        assert_eq!(
            woke.woke(time(900_000)),
            woke,
            "a later wake keeps the first"
        );
        assert_eq!(
            asleep.woke(time(500)).woke_at(),
            Some(time(1_000)),
            "a clock that went backwards wakes the host as it slept"
        );
    }
}
