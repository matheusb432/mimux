use mimux_models::{RemoteHost, RemoteHostSessions, SessionName};
use thiserror::Error;

use super::check_terminal_session::CheckTerminalSessionOk;

#[derive(Debug)]
pub struct CheckRemoteTerminalSession {
    pub host: RemoteHost,
    pub session_name: SessionName,
}

#[derive(Debug, Error)]
#[error("{0} is not a configured remote host")]
pub struct UnknownRemoteHost(pub RemoteHost);

/// Answers from the host's latest listing; until a listing shows the session ended, it counts as
/// live, so its attachment can report what it finds.
pub fn execute(
    query: CheckRemoteTerminalSession,
    remote_hosts: &[RemoteHostSessions],
) -> Result<CheckTerminalSessionOk, UnknownRemoteHost> {
    let listing = remote_hosts
        .iter()
        .find(|state| state.host == query.host)
        .map(|state| &state.listing)
        .ok_or(UnknownRemoteHost(query.host))?;
    Ok(if listing.lists_as_ended(&query.session_name) {
        CheckTerminalSessionOk::Missing
    } else {
        CheckTerminalSessionOk::Live
    })
}

#[cfg(test)]
mod tests {
    use mimux_models::{RemoteHost, RemoteHostListing, RemoteHostSessions, SessionName};

    use super::{CheckRemoteTerminalSession, CheckTerminalSessionOk};
    use crate::terminal::check_remote_terminal_session;

    fn host() -> RemoteHost {
        RemoteHost::try_new("notebook".to_owned()).unwrap()
    }

    fn session(name: &str) -> SessionName {
        SessionName::try_new(name.to_owned()).unwrap()
    }

    fn check(listing: RemoteHostListing, name: &str) -> CheckTerminalSessionOk {
        check_remote_terminal_session::execute(
            CheckRemoteTerminalSession {
                host: host(),
                session_name: session(name),
            },
            &[RemoteHostSessions {
                connection: mimux_models::RemoteHostConnection::default(),
                host: host(),
                listing,
                wake: mimux_models::RemoteHostWake::default(),
                wakeable_hosts: Vec::new(),
            }],
        )
        .unwrap()
    }

    #[test]
    fn only_a_current_listing_reports_a_remote_session_missing() {
        let running = || RemoteHostListing::Running(vec![session("alpha")]);
        assert_eq!(check(running(), "alpha"), CheckTerminalSessionOk::Live);
        assert_eq!(check(running(), "beta"), CheckTerminalSessionOk::Missing);
        assert_eq!(
            check(RemoteHostListing::Pending, "beta"),
            CheckTerminalSessionOk::Live
        );
        assert_eq!(
            check(
                RemoteHostListing::Unreachable {
                    cause: mimux_models::RemoteHostUnavailableCause::NotAnswering,
                    reason: "cannot reach notebook".to_owned(),
                    last_known_sessions: Vec::new(),
                },
                "beta"
            ),
            CheckTerminalSessionOk::Live
        );
        assert!(
            check_remote_terminal_session::execute(
                CheckRemoteTerminalSession {
                    host: host(),
                    session_name: session("alpha"),
                },
                &[]
            )
            .is_err()
        );
    }
}
