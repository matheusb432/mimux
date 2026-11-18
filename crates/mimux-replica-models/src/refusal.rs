use crate::REPLICA_CLOCK_LEAD_MAX;

/// Why a record from a peer does not apply here yet, which parks it until it does.
#[derive(Clone, Debug, Eq, PartialEq, thiserror::Error)]
pub enum ReplicaApplyRefusal {
    /// A record it references has not arrived here.
    #[error("it references {0}, which this box does not hold yet")]
    MissingReference(String),
    /// It holds a value another record here holds, which only one may.
    #[error("it clashes with another record here: {0}")]
    Clash(String),
    /// It is a tombstone of a record that something here still references.
    #[error("something here still references it")]
    Referenced,
    /// This database rejects its values.
    #[error("this box rejects its values: {0}")]
    Invalid(String),
    /// Its version reads further ahead of this box's clock than a clock may run, which taking it
    /// would carry into every later version here.
    #[error(
        "its version runs more than {} minutes ahead of this box's clock; check both boxes' clocks",
        REPLICA_CLOCK_LEAD_MAX.as_secs() / 60
    )]
    ClockAhead,
    /// This build does not know its kind or cannot decode its value, as when a newer peer added
    /// them; it waits for this box to be upgraded rather than reading as something else.
    #[error("this Mimux cannot read it: {0}; upgrade it")]
    Unreadable(String),
}
