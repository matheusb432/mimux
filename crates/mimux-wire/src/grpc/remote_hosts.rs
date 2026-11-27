use mimux_models::{
    RemoteHost, RemoteHostConnection, RemoteHostListing, RemoteHostSessions, RemoteHostTime,
    RemoteHostUnavailable, SessionName,
};

use super::DecodeModelError;
use crate::pb;

impl From<RemoteHostConnection> for pb::RemoteHostConnection {
    fn from(connection: RemoteHostConnection) -> Self {
        Self {
            last_seen_unix_millis: connection.last_seen().map(RemoteHostTime::unix_millis),
            disconnected_since_unix_millis: connection
                .disconnected_since()
                .map(RemoteHostTime::unix_millis),
        }
    }
}

impl TryFrom<pb::RemoteHostConnection> for RemoteHostConnection {
    type Error = DecodeModelError;

    fn try_from(connection: pb::RemoteHostConnection) -> Result<Self, Self::Error> {
        Self::try_new(
            connection
                .last_seen_unix_millis
                .map(RemoteHostTime::from_unix_millis),
            connection
                .disconnected_since_unix_millis
                .map(RemoteHostTime::from_unix_millis),
        )
        .map_err(|_| DecodeModelError::InvalidField("remote_hosts.connection"))
    }
}

impl From<RemoteHostUnavailable> for pb::TerminalHostUnavailable {
    fn from(unavailable: RemoteHostUnavailable) -> Self {
        Self {
            host: unavailable.host().to_string(),
            reason: unavailable.reason().to_owned(),
            connection: Some(unavailable.connection().into()),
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
        Ok(Self::new(host, unavailable.reason, connection))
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
        Self {
            host: state.host.to_string(),
            connection: Some(state.connection.into()),
            last_known_session_names,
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

        let host = RemoteHost::try_new(state.host)
            .map_err(|_| DecodeModelError::InvalidField("remote_hosts.host"))?;
        if !state.last_known_session_names.is_empty()
            && !matches!(state.listing, Some(Listing::Unreachable(_)))
        {
            return Err(DecodeModelError::InvalidField(
                "remote_hosts.last_known_session_names",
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
        Ok(Self {
            host,
            listing,
            connection: state
                .connection
                .map(RemoteHostConnection::try_from)
                .transpose()?
                .unwrap_or_default(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn connection_history_round_trips_and_rejects_invalid_timestamps() {
        for (last_seen, disconnected_since) in
            [(None, None), (Some(-10), None), (Some(10), Some(20))]
        {
            let connection = RemoteHostConnection::try_new(
                last_seen.map(RemoteHostTime::from_unix_millis),
                disconnected_since.map(RemoteHostTime::from_unix_millis),
            )
            .unwrap();
            let state = RemoteHostSessions {
                host: RemoteHost::try_new("notebook".to_owned()).unwrap(),
                listing: RemoteHostListing::Unreachable {
                    reason: "offline".to_owned(),
                    last_known_sessions: Vec::new(),
                },
                connection,
            };
            assert_eq!(
                RemoteHostSessions::try_from(pb::RemoteHostSessions::from(state.clone())),
                Ok(state)
            );
        }
        for (last_seen_unix_millis, disconnected_since_unix_millis) in
            [(None, Some(1)), (Some(2), Some(1))]
        {
            assert_eq!(
                RemoteHostSessions::try_from(pb::RemoteHostSessions {
                    host: "notebook".to_owned(),
                    connection: Some(pb::RemoteHostConnection {
                        last_seen_unix_millis,
                        disconnected_since_unix_millis
                    }),
                    ..pb::RemoteHostSessions::default()
                }),
                Err(DecodeModelError::InvalidField("remote_hosts.connection"))
            );
        }
        let previous = RemoteHostSessions::try_from(pb::RemoteHostSessions {
            host: "notebook".to_owned(),
            ..pb::RemoteHostSessions::default()
        })
        .unwrap();
        assert_eq!(previous.connection, RemoteHostConnection::default());
    }

    #[test]
    fn an_unavailable_host_round_trips_and_rejects_an_invalid_host_or_history() {
        let unavailable = RemoteHostUnavailable::new(
            RemoteHost::try_new("notebook".to_owned()).unwrap(),
            "ssh: connect to host notebook port 22: Connection timed out".to_owned(),
            RemoteHostConnection::try_new(
                Some(RemoteHostTime::from_unix_millis(10)),
                Some(RemoteHostTime::from_unix_millis(20)),
            )
            .unwrap(),
        );
        assert_eq!(
            RemoteHostUnavailable::try_from(pb::TerminalHostUnavailable::from(unavailable.clone())),
            Ok(unavailable)
        );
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
                reason: String::new(),
                connection: Some(pb::RemoteHostConnection {
                    last_seen_unix_millis: None,
                    disconnected_since_unix_millis: Some(1),
                }),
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
                reason: "host unavailable".to_owned(),
                last_known_sessions: vec![SessionName::try_new("alpha-2".to_owned()).unwrap()],
            },
        ] {
            let state = RemoteHostSessions {
                connection: RemoteHostConnection::default(),
                host: RemoteHost::try_new("notebook".to_owned()).unwrap(),
                listing,
            };
            assert_eq!(
                RemoteHostSessions::try_from(pb::RemoteHostSessions::from(state.clone())).unwrap(),
                state
            );
        }
        assert_eq!(
            RemoteHostSessions::try_from(pb::RemoteHostSessions {
                connection: None,
                host: "-option".to_owned(),
                listing: None,
                last_known_session_names: Vec::new(),
            }),
            Err(DecodeModelError::InvalidField("remote_hosts.host"))
        );
        assert_eq!(
            RemoteHostSessions::try_from(pb::RemoteHostSessions {
                connection: None,
                host: "notebook".to_owned(),
                listing: Some(pb::remote_host_sessions::Listing::Running(
                    pb::RemoteSessionNames {
                        session_names: vec!["alpha:2".to_owned()],
                    }
                )),
                last_known_session_names: Vec::new(),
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
                    connection: None,
                    host: "notebook".to_owned(),
                    listing,
                    last_known_session_names: vec!["alpha".to_owned()],
                }),
                Err(DecodeModelError::InvalidField(
                    "remote_hosts.last_known_session_names"
                ))
            );
        }
    }
}
