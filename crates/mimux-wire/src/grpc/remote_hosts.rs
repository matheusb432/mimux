use mimux_models::{RemoteHost, RemoteHostListing, RemoteHostSessions, SessionName};

use super::DecodeModelError;
use crate::pb;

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
        Ok(Self { host, listing })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
                host: "-option".to_owned(),
                listing: None,
                last_known_session_names: Vec::new(),
            }),
            Err(DecodeModelError::InvalidField("remote_hosts.host"))
        );
        assert_eq!(
            RemoteHostSessions::try_from(pb::RemoteHostSessions {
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
