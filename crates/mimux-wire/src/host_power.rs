//! What a box announces about its own power: to its peers as the single entry of its `power`
//! presence list, and to the clients it serves as a notice on a stream it opens before closing
//! their connection.

use mimux_models::{
    RemoteHostPowerChangeKind, RemoteHostPowerDown, RemoteHostShutdownKind, RemoteHostSleepReason,
};
use mimux_replica_models::{PresenceEntry, PresenceError, PresenceList, ReplicaModuleName};
use prost::Message as _;
use thiserror::Error;

use crate::pb;

/// The presence module whose list carries a box's latest power announcement.
pub const POWER_PRESENCE_MODULE: &str = "power";
/// Bounds a notice a client reads from the stream that carries it.
pub const STREAM_CONNECTION_NOTICE_BYTES_MAX: usize = 256;

/// A box's announcement of its own power, with the time on its own clock for logs.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct HostPowerAnnouncement {
    pub kind: RemoteHostPowerChangeKind,
    pub sent_at_unix_millis: i64,
}

/// A notice a server sends a client apart from every subscription.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StreamConnectionNotice {
    /// The server's box is going to sleep or shutting down, and closes the connection next.
    GoingDown {
        down: RemoteHostPowerDown,
        sent_at_unix_millis: i64,
    },
}

#[derive(Debug, Error)]
pub enum DecodeHostPowerError {
    #[error("the power announcement is not protobuf: {0}")]
    Protobuf(#[from] prost::DecodeError),
    #[error("the power announcement names no change this build knows")]
    UnknownChange,
    #[error("a power presence list holds {0} entries instead of one")]
    EntryCount(usize),
    #[error("the notice names nothing this build knows")]
    UnknownNotice,
    #[error("the notice announces a wake, which closes no connection")]
    NoticeNotDown,
    #[error("the notice is longer than {STREAM_CONNECTION_NOTICE_BYTES_MAX} bytes")]
    NoticeTooLong,
}

impl From<HostPowerAnnouncement> for pb::HostPowerAnnouncement {
    fn from(announcement: HostPowerAnnouncement) -> Self {
        let mut encoded = Self {
            sent_at_unix_millis: announcement.sent_at_unix_millis,
            ..Self::default()
        };
        match announcement.kind {
            RemoteHostPowerChangeKind::Down(RemoteHostPowerDown::Sleep(reason)) => {
                encoded.set_change(pb::HostPowerChange::Sleep);
                encoded.set_sleep_reason(reason.into());
            }
            RemoteHostPowerChangeKind::Down(RemoteHostPowerDown::Shutdown(kind)) => {
                encoded.set_change(pb::HostPowerChange::Shutdown);
                encoded.set_shutdown_kind(kind.into());
            }
            RemoteHostPowerChangeKind::Woke => encoded.set_change(pb::HostPowerChange::Woke),
        }
        encoded
    }
}

impl TryFrom<pb::HostPowerAnnouncement> for HostPowerAnnouncement {
    type Error = DecodeHostPowerError;

    fn try_from(announcement: pb::HostPowerAnnouncement) -> Result<Self, Self::Error> {
        let kind = match pb::HostPowerChange::try_from(announcement.change) {
            Ok(pb::HostPowerChange::Sleep) => {
                RemoteHostPowerChangeKind::Down(RemoteHostPowerDown::Sleep(
                    RemoteHostSleepReason::from(announcement.sleep_reason()),
                ))
            }
            Ok(pb::HostPowerChange::Shutdown) => {
                RemoteHostPowerChangeKind::Down(RemoteHostPowerDown::Shutdown(
                    RemoteHostShutdownKind::from(announcement.shutdown_kind()),
                ))
            }
            Ok(pb::HostPowerChange::Woke) => RemoteHostPowerChangeKind::Woke,
            Ok(pb::HostPowerChange::Unspecified) | Err(_) => {
                return Err(DecodeHostPowerError::UnknownChange);
            }
        };
        Ok(Self {
            kind,
            sent_at_unix_millis: announcement.sent_at_unix_millis,
        })
    }
}

/// Why a power announcement does not fit a presence list.
#[derive(Debug, Error)]
pub enum PowerPresenceError {
    #[error("the power module's name is no module name")]
    Module,
    #[error(transparent)]
    Presence(#[from] PresenceError),
}

/// Whether `list` is a box's `power` presence list.
#[must_use]
pub fn is_power_presence(list: &PresenceList) -> bool {
    list.module().to_string() == POWER_PRESENCE_MODULE
}

/// The presence list that carries `announcement` to the box's peers.
pub fn power_presence(
    announcement: HostPowerAnnouncement,
) -> Result<PresenceList, PowerPresenceError> {
    let module = ReplicaModuleName::try_new(POWER_PRESENCE_MODULE.to_owned())
        .map_err(|_| PowerPresenceError::Module)?;
    let encoded = pb::HostPowerAnnouncement::from(announcement).encode_to_vec();
    Ok(PresenceList::try_new(
        module,
        vec![PresenceEntry::try_new(encoded)?],
    )?)
}

/// The announcement a peer's `power` presence list carries, `None` for an empty list, as a peer
/// that stopped publishing leaves.
pub fn decode_power_presence(
    list: &PresenceList,
) -> Result<Option<HostPowerAnnouncement>, DecodeHostPowerError> {
    match list.entries() {
        [] => Ok(None),
        [entry] => {
            let announcement = pb::HostPowerAnnouncement::decode(entry.as_bytes())?;
            HostPowerAnnouncement::try_from(announcement).map(Some)
        }
        entries => Err(DecodeHostPowerError::EntryCount(entries.len())),
    }
}

/// The bytes of a notice that the server's box is going down, as `announcement` says.
#[must_use]
pub fn encode_stream_connection_notice(notice: StreamConnectionNotice) -> Vec<u8> {
    let StreamConnectionNotice::GoingDown {
        down,
        sent_at_unix_millis,
    } = notice;
    pb::StreamConnectionNotice {
        notice: Some(pb::stream_connection_notice::Notice::GoingDown(
            HostPowerAnnouncement {
                kind: RemoteHostPowerChangeKind::Down(down),
                sent_at_unix_millis,
            }
            .into(),
        )),
    }
    .encode_to_vec()
}

/// Decodes a notice the server sent on a stream of its own.
pub fn decode_stream_connection_notice(
    bytes: &[u8],
) -> Result<StreamConnectionNotice, DecodeHostPowerError> {
    if bytes.len() > STREAM_CONNECTION_NOTICE_BYTES_MAX {
        return Err(DecodeHostPowerError::NoticeTooLong);
    }
    match pb::StreamConnectionNotice::decode(bytes)?.notice {
        Some(pb::stream_connection_notice::Notice::GoingDown(announcement)) => {
            let announcement = HostPowerAnnouncement::try_from(announcement)?;
            match announcement.kind {
                RemoteHostPowerChangeKind::Down(down) => Ok(StreamConnectionNotice::GoingDown {
                    down,
                    sent_at_unix_millis: announcement.sent_at_unix_millis,
                }),
                RemoteHostPowerChangeKind::Woke => Err(DecodeHostPowerError::NoticeNotDown),
            }
        }
        None => Err(DecodeHostPowerError::UnknownNotice),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const IDLE: RemoteHostPowerChangeKind =
        RemoteHostPowerChangeKind::Down(RemoteHostPowerDown::Sleep(RemoteHostSleepReason::Idle));

    #[test]
    fn every_power_change_round_trips_through_its_presence_list() {
        for kind in [
            IDLE,
            RemoteHostPowerChangeKind::Down(RemoteHostPowerDown::Sleep(
                RemoteHostSleepReason::LidClosed,
            )),
            RemoteHostPowerChangeKind::Down(RemoteHostPowerDown::Sleep(
                RemoteHostSleepReason::Requested,
            )),
            RemoteHostPowerChangeKind::Down(RemoteHostPowerDown::Sleep(
                RemoteHostSleepReason::Unknown,
            )),
            RemoteHostPowerChangeKind::Down(RemoteHostPowerDown::Shutdown(
                RemoteHostShutdownKind::PowerOff,
            )),
            RemoteHostPowerChangeKind::Down(RemoteHostPowerDown::Shutdown(
                RemoteHostShutdownKind::Reboot,
            )),
            RemoteHostPowerChangeKind::Down(RemoteHostPowerDown::Shutdown(
                RemoteHostShutdownKind::Unknown,
            )),
            RemoteHostPowerChangeKind::Woke,
        ] {
            let announcement = HostPowerAnnouncement {
                kind,
                sent_at_unix_millis: 1_764_285_732_000,
            };
            let list = power_presence(announcement).unwrap();
            assert!(is_power_presence(&list));
            assert_eq!(
                decode_power_presence(&list).unwrap(),
                Some(announcement),
                "{kind:?}"
            );
        }
    }

    #[test]
    fn an_empty_list_announces_nothing_and_a_bad_one_fails_as_a_typed_error() {
        let list = |entries: Vec<Vec<u8>>| {
            PresenceList::try_new(
                ReplicaModuleName::try_new(POWER_PRESENCE_MODULE.to_owned()).unwrap(),
                entries
                    .into_iter()
                    .map(|entry| PresenceEntry::try_new(entry).unwrap())
                    .collect(),
            )
            .unwrap()
        };
        assert_eq!(decode_power_presence(&list(Vec::new())).unwrap(), None);
        assert!(matches!(
            decode_power_presence(&list(vec![vec![0xff, 0xff]])),
            Err(DecodeHostPowerError::Protobuf(_))
        ));
        let unknown = pb::HostPowerAnnouncement {
            change: 99,
            ..pb::HostPowerAnnouncement::default()
        };
        assert!(matches!(
            decode_power_presence(&list(vec![unknown.encode_to_vec()])),
            Err(DecodeHostPowerError::UnknownChange)
        ));
        let one = power_presence(HostPowerAnnouncement {
            kind: IDLE,
            sent_at_unix_millis: 0,
        })
        .unwrap()
        .entries()[0]
            .as_bytes()
            .to_vec();
        assert!(matches!(
            decode_power_presence(&list(vec![one.clone(), one])),
            Err(DecodeHostPowerError::EntryCount(2))
        ));
    }

    #[test]
    fn a_going_down_notice_round_trips_and_anything_else_fails_as_a_typed_error() {
        let notice = StreamConnectionNotice::GoingDown {
            down: RemoteHostPowerDown::Sleep(RemoteHostSleepReason::LidClosed),
            sent_at_unix_millis: 42,
        };
        let bytes = encode_stream_connection_notice(notice);
        assert!(bytes.len() <= STREAM_CONNECTION_NOTICE_BYTES_MAX);
        assert_eq!(decode_stream_connection_notice(&bytes).unwrap(), notice);
        assert!(matches!(
            decode_stream_connection_notice(&[]),
            Err(DecodeHostPowerError::UnknownNotice)
        ));
        let woke = pb::StreamConnectionNotice {
            notice: Some(pb::stream_connection_notice::Notice::GoingDown(
                HostPowerAnnouncement {
                    kind: RemoteHostPowerChangeKind::Woke,
                    sent_at_unix_millis: 0,
                }
                .into(),
            )),
        };
        assert!(matches!(
            decode_stream_connection_notice(&woke.encode_to_vec()),
            Err(DecodeHostPowerError::NoticeNotDown)
        ));
        assert!(matches!(
            decode_stream_connection_notice(&vec![0; STREAM_CONNECTION_NOTICE_BYTES_MAX + 1]),
            Err(DecodeHostPowerError::NoticeTooLong)
        ));
    }
}
