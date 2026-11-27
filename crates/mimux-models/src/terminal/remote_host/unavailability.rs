//! Why a configured host refuses attachments and session creation while this server holds it as
//! unavailable.

use super::{
    RemoteHost, RemoteHostConnection, RemoteHostListing, RemoteHostSessions, RemoteHostTime,
};

/// A configured host this server holds as unavailable: attaching or creating sessions there is
/// refused with this value instead of waiting out a connection attempt.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RemoteHostUnavailable {
    host: RemoteHost,
    reason: String,
    connection: RemoteHostConnection,
}

impl RemoteHostUnavailable {
    /// The host with the diagnostic its latest attempt gave and its contact history.
    #[must_use]
    pub const fn new(host: RemoteHost, reason: String, connection: RemoteHostConnection) -> Self {
        Self {
            host,
            reason,
            connection,
        }
    }

    #[must_use]
    pub const fn host(&self) -> &RemoteHost {
        &self.host
    }

    /// The diagnostic text of the attempt that failed, for logs and details rather than headlines.
    #[must_use]
    pub fn reason(&self) -> &str {
        &self.reason
    }

    #[must_use]
    pub const fn connection(&self) -> RemoteHostConnection {
        self.connection
    }

    /// When this server last reached the host, or `None` when it never has.
    #[must_use]
    pub const fn last_reached(&self) -> Option<RemoteHostTime> {
        self.connection.last_seen()
    }
}

impl RemoteHostSessions {
    /// The refusal an attachment or a session creation on this host receives, which only an
    /// unreachable listing gives: a pending host has not been tried, and a running one answers.
    #[must_use]
    pub fn unavailable(&self) -> Option<RemoteHostUnavailable> {
        match &self.listing {
            RemoteHostListing::Unreachable { reason, .. } => Some(RemoteHostUnavailable::new(
                self.host.clone(),
                reason.clone(),
                self.connection,
            )),
            RemoteHostListing::Pending | RemoteHostListing::Running(_) => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::SessionName;

    fn sessions(listing: RemoteHostListing) -> RemoteHostSessions {
        let mut connection = RemoteHostConnection::default();
        connection.observe_success(RemoteHostTime::from_unix_millis(1_000));
        connection.observe_failure(RemoteHostTime::from_unix_millis(2_000));
        RemoteHostSessions {
            host: RemoteHost::try_new("notebook".to_owned()).unwrap(),
            listing,
            connection,
        }
    }

    #[test]
    fn only_an_unreachable_host_refuses_with_its_name_reason_and_last_contact() {
        let unreachable = sessions(RemoteHostListing::Unreachable {
            reason: "ssh: connect to host notebook port 22: Connection timed out".to_owned(),
            last_known_sessions: vec![SessionName::try_new("alpha".to_owned()).unwrap()],
        });
        let refusal = unreachable.unavailable().unwrap();
        assert_eq!(refusal.host().as_ref(), "notebook");
        assert_eq!(
            refusal.reason(),
            "ssh: connect to host notebook port 22: Connection timed out"
        );
        assert_eq!(refusal.connection(), unreachable.connection);
        assert_eq!(
            refusal.last_reached(),
            Some(RemoteHostTime::from_unix_millis(1_000))
        );

        assert_eq!(sessions(RemoteHostListing::Pending).unavailable(), None);
        assert_eq!(
            sessions(RemoteHostListing::Running(Vec::new())).unavailable(),
            None
        );
    }
}
