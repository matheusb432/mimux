use mimux_models::{
    RemoteHost, RemoteHostConnection, RemoteHostListing, RemoteHostSessions,
    RemoteHostShutdownKind, RemoteHostSleepReason, RemoteHostSleepRecord, RemoteHostTime,
    RemoteHostUnavailable, RemoteHostUnavailableCause, RemoteHostWake, RemoteHostWakeRefusal,
    SessionName,
};

use super::DecodeModelError;
use crate::pb;

impl From<RemoteHostConnection> for pb::RemoteHostConnection {
    fn from(connection: RemoteHostConnection) -> Self {
        Self {
            last_seen_unix_millis: connection.last_answered().map(RemoteHostTime::unix_millis),
            disconnected_since_unix_millis: connection
                .disconnected_since()
                .map(RemoteHostTime::unix_millis),
            unavailable_since_unix_millis: connection
                .unavailable_since()
                .map(RemoteHostTime::unix_millis),
            last_sleep: connection
                .last_sleep()
                .map(|sleep| pb::RemoteHostSleepRecord {
                    slept_at_unix_millis: sleep.slept_at().unix_millis(),
                    woke_at_unix_millis: sleep.woke_at().map(RemoteHostTime::unix_millis),
                }),
        }
    }
}

impl From<RemoteHostWake> for pb::RemoteHostWake {
    fn from(wake: RemoteHostWake) -> Self {
        match wake {
            RemoteHostWake::Ready => Self::Ready,
            RemoteHostWake::Refused(RemoteHostWakeRefusal::Unconfigured) => Self::Unconfigured,
            RemoteHostWake::Refused(RemoteHostWakeRefusal::OtherNetwork) => Self::OtherNetwork,
            RemoteHostWake::Refused(RemoteHostWakeRefusal::NetworkUnknown) => Self::NetworkUnknown,
        }
    }
}

/// An older server's absent value, or a newer server's this one does not know, reads as a host
/// the server cannot wake.
impl From<pb::RemoteHostWake> for RemoteHostWake {
    fn from(wake: pb::RemoteHostWake) -> Self {
        match wake {
            pb::RemoteHostWake::Ready => Self::Ready,
            pb::RemoteHostWake::OtherNetwork => Self::Refused(RemoteHostWakeRefusal::OtherNetwork),
            pb::RemoteHostWake::NetworkUnknown => {
                Self::Refused(RemoteHostWakeRefusal::NetworkUnknown)
            }
            pb::RemoteHostWake::Unconfigured | pb::RemoteHostWake::Unspecified => {
                Self::Refused(RemoteHostWakeRefusal::Unconfigured)
            }
        }
    }
}

/// The reason a refused `WakeRemoteHost` carries.
impl From<RemoteHostWakeRefusal> for pb::ErrorReason {
    fn from(refusal: RemoteHostWakeRefusal) -> Self {
        match refusal {
            RemoteHostWakeRefusal::Unconfigured => Self::WakeUnconfigured,
            RemoteHostWakeRefusal::OtherNetwork => Self::WakeOtherNetwork,
            RemoteHostWakeRefusal::NetworkUnknown => Self::WakeNetworkUnknown,
        }
    }
}

/// The refusal a failed `WakeRemoteHost`'s reason names; any other reason is returned as the
/// error.
impl TryFrom<pb::ErrorReason> for RemoteHostWakeRefusal {
    type Error = pb::ErrorReason;

    fn try_from(reason: pb::ErrorReason) -> Result<Self, Self::Error> {
        match reason {
            pb::ErrorReason::WakeUnconfigured => Ok(Self::Unconfigured),
            pb::ErrorReason::WakeOtherNetwork => Ok(Self::OtherNetwork),
            pb::ErrorReason::WakeNetworkUnknown => Ok(Self::NetworkUnknown),
            other => Err(other),
        }
    }
}

impl From<RemoteHostSleepReason> for pb::RemoteHostSleepReason {
    fn from(reason: RemoteHostSleepReason) -> Self {
        match reason {
            RemoteHostSleepReason::Idle => Self::Idle,
            RemoteHostSleepReason::LidClosed => Self::LidClosed,
            RemoteHostSleepReason::Requested => Self::Requested,
            RemoteHostSleepReason::Unknown => Self::Unspecified,
        }
    }
}

impl From<pb::RemoteHostSleepReason> for RemoteHostSleepReason {
    fn from(reason: pb::RemoteHostSleepReason) -> Self {
        match reason {
            pb::RemoteHostSleepReason::Idle => Self::Idle,
            pb::RemoteHostSleepReason::LidClosed => Self::LidClosed,
            pb::RemoteHostSleepReason::Requested => Self::Requested,
            pb::RemoteHostSleepReason::Unspecified => Self::Unknown,
        }
    }
}

impl From<RemoteHostShutdownKind> for pb::RemoteHostShutdownKind {
    fn from(kind: RemoteHostShutdownKind) -> Self {
        match kind {
            RemoteHostShutdownKind::PowerOff => Self::PowerOff,
            RemoteHostShutdownKind::Reboot => Self::Reboot,
            RemoteHostShutdownKind::Unknown => Self::Unspecified,
        }
    }
}

impl From<pb::RemoteHostShutdownKind> for RemoteHostShutdownKind {
    fn from(kind: pb::RemoteHostShutdownKind) -> Self {
        match kind {
            pb::RemoteHostShutdownKind::PowerOff => Self::PowerOff,
            pb::RemoteHostShutdownKind::Reboot => Self::Reboot,
            pb::RemoteHostShutdownKind::Unspecified => Self::Unknown,
        }
    }
}

impl From<RemoteHostUnavailableCause> for pb::RemoteHostUnavailability {
    fn from(cause: RemoteHostUnavailableCause) -> Self {
        let (sleep_reason, shutdown_kind) = match cause {
            RemoteHostUnavailableCause::WentToSleep { reason } => (
                pb::RemoteHostSleepReason::from(reason),
                pb::RemoteHostShutdownKind::default(),
            ),
            RemoteHostUnavailableCause::ShutDown { kind } => (
                pb::RemoteHostSleepReason::default(),
                pb::RemoteHostShutdownKind::from(kind),
            ),
            RemoteHostUnavailableCause::NotAnswering
            | RemoteHostUnavailableCause::AsleepOrOff
            | RemoteHostUnavailableCause::MimuxNotAnswering
            | RemoteHostUnavailableCause::NetworkUnreachable => (
                pb::RemoteHostSleepReason::default(),
                pb::RemoteHostShutdownKind::default(),
            ),
        };
        let cause = match cause {
            RemoteHostUnavailableCause::NotAnswering => {
                pb::RemoteHostUnavailableCause::NotAnswering
            }
            RemoteHostUnavailableCause::AsleepOrOff => pb::RemoteHostUnavailableCause::AsleepOrOff,
            RemoteHostUnavailableCause::MimuxNotAnswering => {
                pb::RemoteHostUnavailableCause::MimuxNotAnswering
            }
            RemoteHostUnavailableCause::NetworkUnreachable => {
                pb::RemoteHostUnavailableCause::NetworkUnreachable
            }
            RemoteHostUnavailableCause::WentToSleep { .. } => {
                pb::RemoteHostUnavailableCause::WentToSleep
            }
            RemoteHostUnavailableCause::ShutDown { .. } => pb::RemoteHostUnavailableCause::ShutDown,
        };
        Self {
            cause: cause.into(),
            sleep_reason: sleep_reason.into(),
            shutdown_kind: shutdown_kind.into(),
        }
    }
}

/// The cause `unavailability` names; an older server's absent one, or a newer server's cause
/// this one does not know, reads as unclassified, and an announcement's unknown reason as one the
/// host could not tell.
fn decode_cause(
    unavailability: Option<&pb::RemoteHostUnavailability>,
) -> RemoteHostUnavailableCause {
    match unavailability.map(pb::RemoteHostUnavailability::cause) {
        Some(pb::RemoteHostUnavailableCause::WentToSleep) => {
            RemoteHostUnavailableCause::WentToSleep {
                reason: unavailability
                    .map_or_default(pb::RemoteHostUnavailability::sleep_reason)
                    .into(),
            }
        }
        Some(pb::RemoteHostUnavailableCause::ShutDown) => RemoteHostUnavailableCause::ShutDown {
            kind: unavailability
                .map_or_default(pb::RemoteHostUnavailability::shutdown_kind)
                .into(),
        },
        Some(pb::RemoteHostUnavailableCause::AsleepOrOff) => {
            RemoteHostUnavailableCause::AsleepOrOff
        }
        Some(pb::RemoteHostUnavailableCause::MimuxNotAnswering) => {
            RemoteHostUnavailableCause::MimuxNotAnswering
        }
        Some(pb::RemoteHostUnavailableCause::NetworkUnreachable) => {
            RemoteHostUnavailableCause::NetworkUnreachable
        }
        Some(
            pb::RemoteHostUnavailableCause::Unspecified
            | pb::RemoteHostUnavailableCause::NotAnswering,
        )
        | None => RemoteHostUnavailableCause::NotAnswering,
    }
}

impl TryFrom<pb::RemoteHostConnection> for RemoteHostConnection {
    type Error = DecodeModelError;

    fn try_from(connection: pb::RemoteHostConnection) -> Result<Self, Self::Error> {
        let last_sleep = connection
            .last_sleep
            .map(|sleep| {
                RemoteHostSleepRecord::try_new(
                    RemoteHostTime::from_unix_millis(sleep.slept_at_unix_millis),
                    sleep
                        .woke_at_unix_millis
                        .map(RemoteHostTime::from_unix_millis),
                )
            })
            .transpose()
            .map_err(|_| DecodeModelError::InvalidField("remote_hosts.connection.last_sleep"))?;
        Self::try_new(
            connection
                .last_seen_unix_millis
                .map(RemoteHostTime::from_unix_millis),
            connection
                .disconnected_since_unix_millis
                .map(RemoteHostTime::from_unix_millis),
            connection
                .unavailable_since_unix_millis
                .map(RemoteHostTime::from_unix_millis),
        )
        .map(|decoded| decoded.with_last_sleep(last_sleep))
        .map_err(|_| DecodeModelError::InvalidField("remote_hosts.connection"))
    }
}

impl From<RemoteHostUnavailable> for pb::TerminalHostUnavailable {
    fn from(unavailable: RemoteHostUnavailable) -> Self {
        Self {
            host: unavailable.host().to_string(),
            reason: unavailable.reason().to_owned(),
            connection: Some(unavailable.connection().into()),
            unavailability: Some(unavailable.cause().into()),
        }
    }
}

impl TryFrom<pb::TerminalHostUnavailable> for RemoteHostUnavailable {
    type Error = DecodeModelError;

    fn try_from(unavailable: pb::TerminalHostUnavailable) -> Result<Self, Self::Error> {
        let host = RemoteHost::try_new(unavailable.host)
            .map_err(|_| DecodeModelError::InvalidField("host_unavailable.host"))?;
        let connection = unavailable
            .connection
            .map(RemoteHostConnection::try_from)
            .transpose()?
            .unwrap_or_default();
        let cause = decode_cause(unavailable.unavailability.as_ref());
        Ok(Self::new(host, unavailable.reason, cause, connection))
    }
}

impl From<RemoteHostSessions> for pb::RemoteHostSessions {
    fn from(state: RemoteHostSessions) -> Self {
        use pb::remote_host_sessions::Listing;

        let last_known_session_names = match &state.listing {
            RemoteHostListing::Unreachable {
                last_known_sessions,
                ..
            } => last_known_sessions
                .iter()
                .map(ToString::to_string)
                .collect(),
            RemoteHostListing::Pending | RemoteHostListing::Running(_) => Vec::new(),
        };
        let unavailability = match &state.listing {
            RemoteHostListing::Unreachable { cause, .. } => Some((*cause).into()),
            RemoteHostListing::Pending | RemoteHostListing::Running(_) => None,
        };
        Self {
            host: state.host.to_string(),
            wakeable_hosts: state
                .wakeable_hosts
                .iter()
                .map(ToString::to_string)
                .collect(),
            sleep_holds: crate::sleep_hold::encode_sleep_holds(state.connection.sleep_holds()),
            connection: Some(state.connection.into()),
            last_known_session_names,
            unavailability,
            wake: pb::RemoteHostWake::from(state.wake).into(),
            listing: match state.listing {
                RemoteHostListing::Pending => None,
                RemoteHostListing::Running(sessions) => {
                    Some(Listing::Running(pb::RemoteSessionNames {
                        session_names: sessions.into_iter().map(String::from).collect(),
                    }))
                }
                RemoteHostListing::Unreachable { reason, .. } => Some(Listing::Unreachable(reason)),
            },
        }
    }
}

impl TryFrom<pb::RemoteHostSessions> for RemoteHostSessions {
    type Error = DecodeModelError;

    fn try_from(state: pb::RemoteHostSessions) -> Result<Self, Self::Error> {
        use pb::remote_host_sessions::Listing;

        let wake = state.wake().into();
        let host = RemoteHost::try_new(state.host)
            .map_err(|_| DecodeModelError::InvalidField("remote_hosts.host"))?;
        if !state.last_known_session_names.is_empty()
            && !matches!(state.listing, Some(Listing::Unreachable(_)))
        {
            return Err(DecodeModelError::InvalidField(
                "remote_hosts.last_known_session_names",
            ));
        }
        if state.unavailability.is_some() && !matches!(state.listing, Some(Listing::Unreachable(_)))
        {
            return Err(DecodeModelError::InvalidField(
                "remote_hosts.unavailability",
            ));
        }
        let listing = match state.listing {
            None => RemoteHostListing::Pending,
            Some(Listing::Running(running)) => RemoteHostListing::Running(
                running
                    .session_names
                    .into_iter()
                    .map(SessionName::try_new)
                    .collect::<Result<_, _>>()
                    .map_err(|_| DecodeModelError::InvalidField("remote_hosts.session_names"))?,
            ),
            Some(Listing::Unreachable(reason)) => RemoteHostListing::Unreachable {
                reason,
                cause: decode_cause(state.unavailability.as_ref()),
                last_known_sessions: state
                    .last_known_session_names
                    .into_iter()
                    .map(SessionName::try_new)
                    .collect::<Result<_, _>>()
                    .map_err(|_| {
                        DecodeModelError::InvalidField("remote_hosts.last_known_session_names")
                    })?,
            },
        };
        let sleep_holds = crate::sleep_hold::decode_sleep_holds(state.sleep_holds)
            .map_err(|_| DecodeModelError::InvalidField("remote_hosts.sleep_holds"))?;
        let wakeable_hosts = state
            .wakeable_hosts
            .into_iter()
            .map(RemoteHost::try_new)
            .collect::<Result<_, _>>()
            .map_err(|_| DecodeModelError::InvalidField("remote_hosts.wakeable_hosts"))?;
        Ok(Self {
            wake,
            host,
            listing,
            wakeable_hosts,
            connection: state
                .connection
                .map(RemoteHostConnection::try_from)
                .transpose()?
                .unwrap_or_default()
                .with_sleep_holds(sleep_holds),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn time(millis: i64) -> RemoteHostTime {
        RemoteHostTime::from_unix_millis(millis)
    }

    #[test]
    fn wake_availability_round_trips_and_an_older_servers_absent_one_reads_as_unconfigured() {
        for wake in [
            RemoteHostWake::Ready,
            RemoteHostWake::Refused(RemoteHostWakeRefusal::Unconfigured),
            RemoteHostWake::Refused(RemoteHostWakeRefusal::OtherNetwork),
            RemoteHostWake::Refused(RemoteHostWakeRefusal::NetworkUnknown),
        ] {
            assert_eq!(RemoteHostWake::from(pb::RemoteHostWake::from(wake)), wake);
        }
        let older = RemoteHostSessions::try_from(pb::RemoteHostSessions {
            host: "notebook".to_owned(),
            ..pb::RemoteHostSessions::default()
        })
        .unwrap();
        assert_eq!(
            older.wake,
            RemoteHostWake::Refused(RemoteHostWakeRefusal::Unconfigured)
        );
    }

    #[test]
    fn a_wake_refusal_round_trips_through_its_error_reason_and_other_reasons_name_none() {
        for refusal in [
            RemoteHostWakeRefusal::Unconfigured,
            RemoteHostWakeRefusal::OtherNetwork,
            RemoteHostWakeRefusal::NetworkUnknown,
        ] {
            assert_eq!(
                RemoteHostWakeRefusal::try_from(pb::ErrorReason::from(refusal)),
                Ok(refusal)
            );
        }
        assert_eq!(
            RemoteHostWakeRefusal::try_from(pb::ErrorReason::Unexpected),
            Err(pb::ErrorReason::Unexpected)
        );
    }

    #[test]
    fn connection_history_round_trips_and_rejects_invalid_timestamps() {
        for (last_answered, disconnected_since, unavailable_since) in [
            (None, None, None),
            (Some(-10), None, None),
            (Some(10), Some(20), None),
            (Some(10), Some(20), Some(15)),
            (None, None, Some(5)),
        ] {
            let connection = RemoteHostConnection::try_new(
                last_answered.map(time),
                disconnected_since.map(time),
                unavailable_since.map(time),
            )
            .unwrap();
            let state = RemoteHostSessions {
                host: RemoteHost::try_new("notebook".to_owned()).unwrap(),
                listing: RemoteHostListing::Unreachable {
                    reason: "offline".to_owned(),
                    cause: RemoteHostUnavailableCause::AsleepOrOff,
                    last_known_sessions: Vec::new(),
                },
                connection,
                wake: mimux_models::RemoteHostWake::default(),
                wakeable_hosts: Vec::new(),
            };
            assert_eq!(
                RemoteHostSessions::try_from(pb::RemoteHostSessions::from(state.clone())),
                Ok(state)
            );
        }
        for (
            last_seen_unix_millis,
            disconnected_since_unix_millis,
            unavailable_since_unix_millis,
        ) in [
            (None, Some(1), None),
            (Some(2), Some(1), None),
            (Some(2), None, Some(3)),
            (Some(2), Some(4), Some(1)),
            (Some(2), Some(4), Some(5)),
        ] {
            assert_eq!(
                RemoteHostSessions::try_from(pb::RemoteHostSessions {
                    host: "notebook".to_owned(),
                    connection: Some(pb::RemoteHostConnection {
                        last_seen_unix_millis,
                        disconnected_since_unix_millis,
                        unavailable_since_unix_millis,
                        last_sleep: None,
                    }),
                    ..pb::RemoteHostSessions::default()
                }),
                Err(DecodeModelError::InvalidField("remote_hosts.connection"))
            );
        }
        let slept = RemoteHostConnection::try_new(Some(time(10)), None, None)
            .unwrap()
            .with_last_sleep(Some(
                RemoteHostSleepRecord::try_new(time(20), Some(time(30))).unwrap(),
            ));
        assert_eq!(
            RemoteHostConnection::try_from(pb::RemoteHostConnection::from(slept)),
            Ok(slept)
        );
        assert_eq!(
            RemoteHostConnection::try_from(pb::RemoteHostConnection {
                last_sleep: Some(pb::RemoteHostSleepRecord {
                    slept_at_unix_millis: 30,
                    woke_at_unix_millis: Some(20),
                }),
                ..pb::RemoteHostConnection::default()
            }),
            Err(DecodeModelError::InvalidField(
                "remote_hosts.connection.last_sleep"
            ))
        );
        let previous = RemoteHostSessions::try_from(pb::RemoteHostSessions {
            host: "notebook".to_owned(),
            ..pb::RemoteHostSessions::default()
        })
        .unwrap();
        assert_eq!(previous.connection, RemoteHostConnection::default());
    }

    #[test]
    fn a_hosts_sleep_holds_round_trip_beside_its_listing_and_are_absent_while_none_holds() {
        let holds = mimux_models::sleep_hold::SleepHolds {
            agents_working: std::num::NonZeroUsize::new(3)
                .map(mimux_models::agents::AgentsWorking::new),
            terminal_in_use_until: Some(jiff::Timestamp::from_second(1_764_285_780).unwrap()),
        };
        let state = |holds| RemoteHostSessions {
            host: RemoteHost::try_new("notebook".to_owned()).unwrap(),
            listing: RemoteHostListing::Running(Vec::new()),
            connection: RemoteHostConnection::try_new(Some(time(10)), None, None)
                .unwrap()
                .with_sleep_holds(holds),
            wake: mimux_models::RemoteHostWake::default(),
            wakeable_hosts: Vec::new(),
        };
        let held = state(holds);
        assert_eq!(
            RemoteHostSessions::try_from(pb::RemoteHostSessions::from(held.clone())),
            Ok(held)
        );
        let free =
            pb::RemoteHostSessions::from(state(mimux_models::sleep_hold::SleepHolds::default()));
        assert_eq!(free.sleep_holds, None);
    }

    #[test]
    fn the_hosts_a_host_can_wake_round_trip_and_a_name_that_is_no_host_is_refused() {
        let host = |name: &str| RemoteHost::try_new(name.to_owned()).unwrap();
        let state = RemoteHostSessions {
            host: host("nas"),
            listing: RemoteHostListing::Running(Vec::new()),
            connection: RemoteHostConnection::default(),
            wake: mimux_models::RemoteHostWake::default(),
            wakeable_hosts: vec![host("tower"), host("notebook")],
        };
        let encoded = pb::RemoteHostSessions::from(state.clone());
        assert_eq!(encoded.wakeable_hosts, ["tower", "notebook"]);
        assert_eq!(RemoteHostSessions::try_from(encoded.clone()), Ok(state));
        assert_eq!(
            RemoteHostSessions::try_from(pb::RemoteHostSessions {
                wakeable_hosts: vec![String::new()],
                ..encoded
            }),
            Err(DecodeModelError::InvalidField(
                "remote_hosts.wakeable_hosts"
            ))
        );
    }

    #[test]
    fn an_unreachable_listing_carries_its_cause_and_an_older_or_newer_one_reads_as_unclassified() {
        let unreachable = |unavailability| pb::RemoteHostSessions {
            host: "notebook".to_owned(),
            listing: Some(pb::remote_host_sessions::Listing::Unreachable(
                "offline".to_owned(),
            )),
            unavailability,
            ..pb::RemoteHostSessions::default()
        };
        let cause = |state: pb::RemoteHostSessions| {
            RemoteHostSessions::try_from(state)
                .unwrap()
                .unavailable()
                .unwrap()
                .cause()
        };
        for expected in [
            RemoteHostUnavailableCause::NotAnswering,
            RemoteHostUnavailableCause::AsleepOrOff,
            RemoteHostUnavailableCause::MimuxNotAnswering,
            RemoteHostUnavailableCause::NetworkUnreachable,
            RemoteHostUnavailableCause::WentToSleep {
                reason: RemoteHostSleepReason::Idle,
            },
            RemoteHostUnavailableCause::WentToSleep {
                reason: RemoteHostSleepReason::LidClosed,
            },
            RemoteHostUnavailableCause::WentToSleep {
                reason: RemoteHostSleepReason::Requested,
            },
            RemoteHostUnavailableCause::WentToSleep {
                reason: RemoteHostSleepReason::Unknown,
            },
            RemoteHostUnavailableCause::ShutDown {
                kind: RemoteHostShutdownKind::PowerOff,
            },
            RemoteHostUnavailableCause::ShutDown {
                kind: RemoteHostShutdownKind::Reboot,
            },
            RemoteHostUnavailableCause::ShutDown {
                kind: RemoteHostShutdownKind::Unknown,
            },
        ] {
            assert_eq!(cause(unreachable(Some(expected.into()))), expected);
        }
        assert_eq!(
            cause(unreachable(Some(pb::RemoteHostUnavailability {
                cause: pb::RemoteHostUnavailableCause::WentToSleep.into(),
                sleep_reason: 99,
                ..pb::RemoteHostUnavailability::default()
            }))),
            RemoteHostUnavailableCause::WentToSleep {
                reason: RemoteHostSleepReason::Unknown
            },
            "a newer server's reason this one does not know"
        );
        assert_eq!(
            cause(unreachable(None)),
            RemoteHostUnavailableCause::NotAnswering,
            "an older server sends no cause"
        );
        assert_eq!(
            cause(unreachable(Some(pb::RemoteHostUnavailability {
                cause: 99,
                ..pb::RemoteHostUnavailability::default()
            }))),
            RemoteHostUnavailableCause::NotAnswering,
            "a newer server's cause this one does not know"
        );
        assert_eq!(
            RemoteHostSessions::try_from(pb::RemoteHostSessions {
                host: "notebook".to_owned(),
                unavailability: Some(RemoteHostUnavailableCause::AsleepOrOff.into()),
                ..pb::RemoteHostSessions::default()
            }),
            Err(DecodeModelError::InvalidField(
                "remote_hosts.unavailability"
            ))
        );
    }

    #[test]
    fn an_unavailable_host_round_trips_and_rejects_an_invalid_host_or_history() {
        let unavailable = RemoteHostUnavailable::new(
            RemoteHost::try_new("notebook".to_owned()).unwrap(),
            "ssh: connect to host notebook port 22: Connection timed out".to_owned(),
            RemoteHostUnavailableCause::AsleepOrOff,
            RemoteHostConnection::try_new(Some(time(10)), Some(time(20)), Some(time(12))).unwrap(),
        );
        assert_eq!(
            RemoteHostUnavailable::try_from(pb::TerminalHostUnavailable::from(unavailable.clone())),
            Ok(unavailable)
        );
        let older = RemoteHostUnavailable::try_from(pb::TerminalHostUnavailable {
            host: "notebook".to_owned(),
            ..pb::TerminalHostUnavailable::default()
        })
        .unwrap();
        assert_eq!(older.cause(), RemoteHostUnavailableCause::NotAnswering);
        assert_eq!(
            RemoteHostUnavailable::try_from(pb::TerminalHostUnavailable {
                host: "-oProxyCommand=x".to_owned(),
                ..pb::TerminalHostUnavailable::default()
            }),
            Err(DecodeModelError::InvalidField("host_unavailable.host"))
        );
        assert_eq!(
            RemoteHostUnavailable::try_from(pb::TerminalHostUnavailable {
                host: "notebook".to_owned(),
                connection: Some(pb::RemoteHostConnection {
                    last_seen_unix_millis: None,
                    disconnected_since_unix_millis: Some(1),
                    unavailable_since_unix_millis: None,
                    last_sleep: None,
                }),
                ..pb::TerminalHostUnavailable::default()
            }),
            Err(DecodeModelError::InvalidField("remote_hosts.connection"))
        );
    }

    #[test]
    fn remote_listings_preserve_unknown_availability_and_reject_invalid_identities() {
        for listing in [
            RemoteHostListing::Pending,
            RemoteHostListing::Running(Vec::new()),
            RemoteHostListing::Running(vec![SessionName::try_new("alpha-2".to_owned()).unwrap()]),
            RemoteHostListing::Unreachable {
                cause: mimux_models::RemoteHostUnavailableCause::NotAnswering,
                reason: "host unavailable".to_owned(),
                last_known_sessions: vec![SessionName::try_new("alpha-2".to_owned()).unwrap()],
            },
        ] {
            let state = RemoteHostSessions {
                connection: RemoteHostConnection::default(),
                host: RemoteHost::try_new("notebook".to_owned()).unwrap(),
                listing,
                wake: mimux_models::RemoteHostWake::default(),
                wakeable_hosts: Vec::new(),
            };
            assert_eq!(
                RemoteHostSessions::try_from(pb::RemoteHostSessions::from(state.clone())).unwrap(),
                state
            );
        }
        assert_eq!(
            RemoteHostSessions::try_from(pb::RemoteHostSessions {
                unavailability: None,
                connection: None,
                host: "-option".to_owned(),
                listing: None,
                last_known_session_names: Vec::new(),
                wake: 0,
                sleep_holds: None,
                wakeable_hosts: Vec::new(),
            }),
            Err(DecodeModelError::InvalidField("remote_hosts.host"))
        );
        assert_eq!(
            RemoteHostSessions::try_from(pb::RemoteHostSessions {
                unavailability: None,
                connection: None,
                host: "notebook".to_owned(),
                listing: Some(pb::remote_host_sessions::Listing::Running(
                    pb::RemoteSessionNames {
                        session_names: vec!["alpha:2".to_owned()],
                    }
                )),
                last_known_session_names: Vec::new(),
                wake: 0,
                sleep_holds: None,
                wakeable_hosts: Vec::new(),
            }),
            Err(DecodeModelError::InvalidField("remote_hosts.session_names"))
        );
        for listing in [
            None,
            Some(pb::remote_host_sessions::Listing::Running(
                pb::RemoteSessionNames {
                    session_names: Vec::new(),
                },
            )),
        ] {
            assert_eq!(
                RemoteHostSessions::try_from(pb::RemoteHostSessions {
                    unavailability: None,
                    connection: None,
                    host: "notebook".to_owned(),
                    listing,
                    last_known_session_names: vec!["alpha".to_owned()],
                    wake: 0,
                    sleep_holds: None,
                    wakeable_hosts: Vec::new(),
                }),
                Err(DecodeModelError::InvalidField(
                    "remote_hosts.last_known_session_names"
                ))
            );
        }
    }
}
