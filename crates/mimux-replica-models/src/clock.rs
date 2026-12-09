use std::{cmp::Ordering, time::Duration};

use crate::MachineName;

const HLC_COUNTER_BITS: u32 = 16;

/// How far ahead of this box's clock a peer's version may run. Both boxes keep their clocks in
/// step, so a version further ahead comes from a wrong clock, and taking it would leave every
/// later edit here older than it until the wall clock caught up.
pub const REPLICA_CLOCK_LEAD_MAX: Duration = Duration::from_mins(5);

/// A wall clock reading in Unix milliseconds, which an HLC reading carries in its high bits.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct ReplicaWallTime(i64);

impl ReplicaWallTime {
    #[must_use]
    pub const fn from_unix_millis(millis: i64) -> Self {
        Self(millis)
    }

    #[must_use]
    pub const fn unix_millis(self) -> i64 {
        self.0
    }
}

/// A hybrid logical clock reading: Unix milliseconds in the high bits and a counter in the low
/// 16, so readings follow the wall clock and still advance when it stands still or steps back.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct ReplicaHlc(i64);

impl ReplicaHlc {
    #[must_use]
    pub const fn new(raw: i64) -> Self {
        Self(raw)
    }

    #[must_use]
    pub const fn get(self) -> i64 {
        self.0
    }

    /// The reading a clock at this one takes when the wall clock reads `now`.
    #[must_use]
    pub fn tick(self, now: ReplicaWallTime) -> Self {
        Self(
            self.0
                .saturating_add(1)
                .max(now.unix_millis().saturating_mul(1 << HLC_COUNTER_BITS)),
        )
    }

    /// The reading a clock at this one holds after seeing `received`, so that every later tick
    /// outranks it.
    #[must_use]
    pub fn receive(self, received: Self) -> Self {
        self.max(received)
    }

    /// Whether this reading runs more than `lead_max` ahead of the wall clock at `now`.
    #[must_use]
    pub fn leads(self, now: ReplicaWallTime, lead_max: Duration) -> bool {
        let lead_millis = i64::try_from(lead_max.as_millis()).unwrap_or(i64::MAX);
        (self.0 >> HLC_COUNTER_BITS) > now.unix_millis().saturating_add(lead_millis)
    }
}

/// When and where a record last changed. Versions order by clock reading, then by machine name,
/// so two boxes that change one record concurrently agree which change stands.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct ReplicaVersion {
    pub hlc: ReplicaHlc,
    pub machine: MachineName,
}

impl ReplicaVersion {
    /// Whether a record at this version replaces one held at `held`, or held nowhere.
    #[must_use]
    pub fn supersedes(&self, held: Option<&Self>) -> bool {
        held.is_none_or(|held| self > held)
    }
}

impl Ord for ReplicaVersion {
    fn cmp(&self, other: &Self) -> Ordering {
        self.hlc.cmp(&other.hlc).then_with(|| {
            self.machine
                .as_ref()
                .as_bytes()
                .cmp(other.machine.as_ref().as_bytes())
        })
    }
}

impl PartialOrd for ReplicaVersion {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn machine(name: &str) -> MachineName {
        MachineName::try_new(name.to_owned()).unwrap()
    }

    const fn at(millis: i64) -> ReplicaWallTime {
        ReplicaWallTime::from_unix_millis(millis)
    }

    #[test]
    fn a_clock_follows_the_wall_clock_and_advances_when_it_stands_still_or_steps_back() {
        let start = ReplicaHlc::default().tick(at(1_000));
        assert_eq!(start.get(), 1_000 << 16);
        assert_eq!(start.tick(at(1_000)).get(), (1_000 << 16) + 1);
        assert_eq!(start.tick(at(999)).get(), (1_000 << 16) + 1);
        assert_eq!(start.tick(at(1_001)).get(), 1_001 << 16);
    }

    #[test]
    fn a_clock_outranks_what_it_received() {
        let held = ReplicaHlc::default().tick(at(1_000));
        let received = ReplicaHlc::default().tick(at(5_000));
        let after = held.receive(received).tick(at(1_000));
        assert!(after > received);
        assert_eq!(received.receive(held), received);
    }

    #[test]
    fn versions_order_by_clock_then_machine_name() {
        let earlier = ReplicaVersion {
            hlc: ReplicaHlc::new(5),
            machine: machine("tower"),
        };
        let later = ReplicaVersion {
            hlc: ReplicaHlc::new(6),
            machine: machine("gus"),
        };
        let tied = ReplicaVersion {
            hlc: ReplicaHlc::new(6),
            machine: machine("tower"),
        };
        assert!(later.supersedes(Some(&earlier)));
        assert!(!earlier.supersedes(Some(&later)));
        assert!(tied.supersedes(Some(&later)));
        assert!(!later.supersedes(Some(&later)));
        assert!(earlier.supersedes(None));
    }

    #[test]
    fn readings_far_ahead_of_the_wall_clock_lead_it() {
        let lead_max = Duration::from_secs(60);
        let reading = ReplicaHlc::default().tick(at(100_000));
        assert!(!reading.leads(at(100_000), lead_max));
        assert!(!reading.leads(at(40_000), lead_max));
        assert!(reading.leads(at(39_999), lead_max));
    }
}
