//! Whether work may start on a configured host before any connection to it.

use mimux_models::{RemoteHost, RemoteHostListing, RemoteHostSessions, RemoteHostUnavailable};
use thiserror::Error;

/// Why work on a host was refused before any connection to it.
#[derive(Debug, Error)]
pub enum RemoteHostAdmissionError {
    #[error("{0} is not a configured remote host")]
    UnknownHost(RemoteHost),
    #[error("{} is not answering", .0.host())]
    HostUnavailable(Box<RemoteHostUnavailable>),
}

/// Refuses, before any connection, work on a host that is not configured or that the latest
/// listing holds as not answering; answers with the host's listing otherwise, including one not
/// yet listed, which is attempted.
pub fn admit<'a>(
    host: &RemoteHost,
    remote_hosts: &'a [RemoteHostSessions],
) -> Result<&'a RemoteHostListing, RemoteHostAdmissionError> {
    let state = remote_hosts
        .iter()
        .find(|state| &state.host == host)
        .ok_or_else(|| RemoteHostAdmissionError::UnknownHost(host.clone()))?;
    match state.unavailable() {
        Some(unavailable) => Err(RemoteHostAdmissionError::HostUnavailable(Box::new(
            unavailable,
        ))),
        None => Ok(&state.listing),
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "test setup and assertions")]
mod tests {
    use mimux_models::{RemoteHostConnection, RemoteHostUnavailableCause, SessionName};

    use super::*;

    fn host(name: &str) -> RemoteHost {
        RemoteHost::try_new(name.to_owned()).unwrap()
    }

    fn listed(name: &str, listing: RemoteHostListing) -> RemoteHostSessions {
        RemoteHostSessions {
            connection: RemoteHostConnection::default(),
            host: host(name),
            listing,
            wake: mimux_models::RemoteHostWake::default(),
            wakeable_hosts: Vec::new(),
        }
    }

    #[test]
    fn a_host_held_as_not_answering_or_not_configured_is_refused_and_others_are_admitted() {
        let alpha = SessionName::try_new("alpha".to_owned()).unwrap();
        let hosts = [
            listed("notebook", RemoteHostListing::Running(vec![alpha.clone()])),
            listed("rig", RemoteHostListing::Pending),
            listed(
                "tower",
                RemoteHostListing::Unreachable {
                    cause: RemoteHostUnavailableCause::AsleepOrOff,
                    reason: "Tailscale holds tower as offline".to_owned(),
                    last_known_sessions: vec![alpha.clone()],
                },
            ),
        ];

        assert_eq!(
            admit(&host("notebook"), &hosts).unwrap(),
            &RemoteHostListing::Running(vec![alpha])
        );
        assert_eq!(
            admit(&host("rig"), &hosts).unwrap(),
            &RemoteHostListing::Pending
        );
        let refused = admit(&host("tower"), &hosts).unwrap_err();
        assert!(
            matches!(
                &refused,
                RemoteHostAdmissionError::HostUnavailable(unavailable)
                    if unavailable.host() == &host("tower")
                        && unavailable.cause() == RemoteHostUnavailableCause::AsleepOrOff
            ),
            "{refused:?}"
        );
        assert!(matches!(
            admit(&host("elsewhere"), &hosts).unwrap_err(),
            RemoteHostAdmissionError::UnknownHost(unknown) if unknown == host("elsewhere")
        ));
    }
}
