//! What holds a box's sleep off: to its peers as the single entry of its `sleep_hold` presence
//! list, and to its clients beside its other hosts and in its authentication answer.

use std::num::NonZeroUsize;

use mimux_models::{agents::AgentsWorking, sleep_hold::SleepHolds};
use mimux_replica_models::{PresenceEntry, PresenceError, PresenceList, ReplicaModuleName};
use prost::Message as _;
use thiserror::Error;

use crate::pb;

/// The presence module whose list carries what holds a box's sleep off.
pub const SLEEP_HOLD_PRESENCE_MODULE: &str = "sleep_hold";

#[derive(Debug, Error)]
pub enum DecodeSleepHoldsError {
    #[error("the sleep holds are not protobuf: {0}")]
    Protobuf(#[from] prost::DecodeError),
    #[error("the sleep holds count more agents than this machine can")]
    AgentsWorking,
    #[error("the terminal hold ends outside the times this build reads")]
    TerminalInUseUntil,
    #[error("a sleep hold presence list holds {0} entries instead of at most one")]
    EntryCount(usize),
}

impl From<SleepHolds> for pb::HostSleepHolds {
    fn from(holds: SleepHolds) -> Self {
        Self {
            agents_working: holds.agents_working.map_or(0, |working| {
                u32::try_from(working.count().get()).unwrap_or(u32::MAX)
            }),
            terminal_in_use_until_unix_millis: holds
                .terminal_in_use_until
                .map(jiff::Timestamp::as_millisecond),
        }
    }
}

impl TryFrom<pb::HostSleepHolds> for SleepHolds {
    type Error = DecodeSleepHoldsError;

    fn try_from(holds: pb::HostSleepHolds) -> Result<Self, Self::Error> {
        let agents_working = usize::try_from(holds.agents_working)
            .map_err(|_| DecodeSleepHoldsError::AgentsWorking)?;
        let terminal_in_use_until = holds
            .terminal_in_use_until_unix_millis
            .map(jiff::Timestamp::from_millisecond)
            .transpose()
            .map_err(|_| DecodeSleepHoldsError::TerminalInUseUntil)?;
        Ok(Self {
            agents_working: NonZeroUsize::new(agents_working).map(AgentsWorking::new),
            terminal_in_use_until,
        })
    }
}

/// What a box sends of `holds` where absence says nothing holds its sleep off.
#[must_use]
pub fn encode_sleep_holds(holds: SleepHolds) -> Option<pb::HostSleepHolds> {
    (!holds.is_empty()).then(|| holds.into())
}

/// What `holds` says, nothing holding a box's sleep off without it.
pub fn decode_sleep_holds(
    holds: Option<pb::HostSleepHolds>,
) -> Result<SleepHolds, DecodeSleepHoldsError> {
    holds.map_or(Ok(SleepHolds::default()), SleepHolds::try_from)
}

/// Why sleep holds do not fit a presence list.
#[derive(Debug, Error)]
pub enum SleepHoldPresenceError {
    #[error("the sleep hold module's name is no module name")]
    Module,
    #[error(transparent)]
    Presence(#[from] PresenceError),
}

/// Whether `list` is a box's `sleep_hold` presence list.
#[must_use]
pub fn is_sleep_hold_presence(list: &PresenceList) -> bool {
    list.module().as_str() == SLEEP_HOLD_PRESENCE_MODULE
}

/// The presence list that carries `holds` to the box's peers: empty while nothing holds its sleep
/// off.
pub fn sleep_hold_presence(holds: SleepHolds) -> Result<PresenceList, SleepHoldPresenceError> {
    let module = ReplicaModuleName::try_new(SLEEP_HOLD_PRESENCE_MODULE.to_owned())
        .map_err(|_| SleepHoldPresenceError::Module)?;
    let entries = encode_sleep_holds(holds)
        .map(|holds| PresenceEntry::try_new(holds.encode_to_vec()))
        .transpose()?;
    Ok(PresenceList::try_new(
        module,
        entries.into_iter().collect(),
    )?)
}

/// What a peer's `sleep_hold` presence list says holds its sleep off.
pub fn decode_sleep_hold_presence(
    list: &PresenceList,
) -> Result<SleepHolds, DecodeSleepHoldsError> {
    match list.entries() {
        [] => Ok(SleepHolds::default()),
        [entry] => SleepHolds::try_from(pb::HostSleepHolds::decode(entry.as_bytes())?),
        entries => Err(DecodeSleepHoldsError::EntryCount(entries.len())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sleep_holds_round_trip_through_their_presence_list_and_nothing_leaves_it_empty() {
        let holds = SleepHolds {
            agents_working: NonZeroUsize::new(2).map(AgentsWorking::new),
            terminal_in_use_until: Some(jiff::Timestamp::from_second(1_764_285_780).unwrap()),
        };
        let list = sleep_hold_presence(holds).unwrap();
        assert!(is_sleep_hold_presence(&list));
        assert_eq!(decode_sleep_hold_presence(&list).unwrap(), holds);

        let empty = sleep_hold_presence(SleepHolds::default()).unwrap();
        assert!(
            empty.entries().is_empty(),
            "a box that nothing holds sends no entry"
        );
        assert_eq!(
            decode_sleep_hold_presence(&empty).unwrap(),
            SleepHolds::default()
        );
    }

    #[test]
    fn an_unreadable_hold_fails_as_a_typed_error() {
        let list = |entries: Vec<Vec<u8>>| {
            PresenceList::try_new(
                ReplicaModuleName::try_new(SLEEP_HOLD_PRESENCE_MODULE.to_owned()).unwrap(),
                entries
                    .into_iter()
                    .map(|entry| PresenceEntry::try_new(entry).unwrap())
                    .collect(),
            )
            .unwrap()
        };
        assert!(matches!(
            decode_sleep_hold_presence(&list(vec![vec![0xff, 0xff]])),
            Err(DecodeSleepHoldsError::Protobuf(_))
        ));
        let beyond_time = pb::HostSleepHolds {
            agents_working: 0,
            terminal_in_use_until_unix_millis: Some(i64::MAX),
        };
        assert!(matches!(
            decode_sleep_hold_presence(&list(vec![beyond_time.encode_to_vec()])),
            Err(DecodeSleepHoldsError::TerminalInUseUntil)
        ));
        let one = pb::HostSleepHolds {
            agents_working: 1,
            terminal_in_use_until_unix_millis: None,
        }
        .encode_to_vec();
        assert!(matches!(
            decode_sleep_hold_presence(&list(vec![one.clone(), one])),
            Err(DecodeSleepHoldsError::EntryCount(2))
        ));
    }
}
