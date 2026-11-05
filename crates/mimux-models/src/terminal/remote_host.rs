//! Hosts reached over SSH and the sessions identified by the host that runs them.

use std::{
    fmt::{self, Display, Formatter},
    str::FromStr,
};

use thiserror::Error;

use super::SessionName;

/// DNS names stop at 253 bytes, and SSH aliases are rarely longer than host names.
const REMOTE_HOST_BYTES_MAX: usize = 253;

/// An SSH destination, normally a `Host` alias from this machine's SSH configuration.
///
/// It holds only ASCII letters, digits, `.`, `_`, `-`, and `@`, and never starts with `-`, so
/// `ssh` cannot read it as an option and it cannot contain the `:` that separates it from a
/// session in labels and keys.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct RemoteHost(String);

impl RemoteHost {
    pub fn try_new(value: String) -> Result<Self, RemoteHostError> {
        let is_valid = !value.is_empty()
            && value.len() <= REMOTE_HOST_BYTES_MAX
            && !value.starts_with('-')
            && value.bytes().all(|byte| {
                byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-' | b'@')
            });
        if !is_valid {
            return Err(RemoteHostError);
        }
        Ok(Self(value))
    }
}

impl AsRef<str> for RemoteHost {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl FromStr for RemoteHost {
    type Err = RemoteHostError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Self::try_new(value.to_owned())
    }
}

impl Display for RemoteHost {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

#[derive(Debug, Error)]
#[error(
    "a remote host is an SSH alias of up to 253 ASCII letters, digits, `.`, `_`, `-`, or `@` that does not start with `-`"
)]
pub struct RemoteHostError;

/// A multiplexer session together with the host that runs it; no host means this machine.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct HostSession {
    host: Option<RemoteHost>,
    name: SessionName,
}

impl HostSession {
    #[must_use]
    pub const fn local(name: SessionName) -> Self {
        Self { host: None, name }
    }

    #[must_use]
    pub const fn remote(host: RemoteHost, name: SessionName) -> Self {
        Self {
            host: Some(host),
            name,
        }
    }

    #[must_use]
    pub const fn host(&self) -> Option<&RemoteHost> {
        self.host.as_ref()
    }

    #[must_use]
    pub const fn name(&self) -> &SessionName {
        &self.name
    }

    /// Encodes the session as `name`, or `host:name` for another host; neither contains `:`.
    #[must_use]
    pub fn key(&self) -> String {
        match &self.host {
            Some(host) => format!("{host}:{}", self.name),
            None => self.name.to_string(),
        }
    }

    /// Decodes a [`Self::key`].
    #[must_use]
    pub fn from_key(key: &str) -> Option<Self> {
        Some(match key.split_once(':') {
            Some((host, name)) => Self::remote(
                RemoteHost::try_new(host.to_owned()).ok()?,
                SessionName::try_new(name.to_owned()).ok()?,
            ),
            None => Self::local(SessionName::try_new(key.to_owned()).ok()?),
        })
    }
}

/// What the latest listing of a configured host's tmux sessions found.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum RemoteHostListing {
    /// No listing has finished yet.
    Pending,
    Running(Vec<SessionName>),
    Unreachable {
        reason: String,
        last_known_sessions: Vec<SessionName>,
    },
}

impl RemoteHostListing {
    /// Retains the last successful listing for display without asserting current availability.
    #[must_use]
    pub fn sessions_last_known(&self) -> &[SessionName] {
        match self {
            Self::Pending => &[],
            Self::Running(sessions)
            | Self::Unreachable {
                last_known_sessions: sessions,
                ..
            } => sessions,
        }
    }

    #[must_use]
    pub fn runs(&self, session: &SessionName) -> bool {
        matches!(self, Self::Running(sessions) if sessions.contains(session))
    }

    /// Only a current listing proves that a session is not running.
    #[must_use]
    pub fn lists_as_ended(&self, session: &SessionName) -> bool {
        matches!(self, Self::Running(sessions) if !sessions.contains(session))
    }
}

/// An observation timestamp on the observing server's clock, in Unix milliseconds.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct RemoteHostTime(i64);

impl RemoteHostTime {
    #[must_use]
    pub const fn from_unix_millis(value: i64) -> Self {
        Self(value)
    }

    #[must_use]
    pub const fn unix_millis(self) -> i64 {
        self.0
    }
}

/// Successful contact and the first failure of the current outage, independently of capability.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct RemoteHostConnection {
    last_seen: Option<RemoteHostTime>,
    disconnected_since: Option<RemoteHostTime>,
}

impl RemoteHostConnection {
    pub fn try_new(
        last_seen: Option<RemoteHostTime>,
        disconnected_since: Option<RemoteHostTime>,
    ) -> Result<Self, RemoteHostConnectionError> {
        if let Some(disconnected_since) = disconnected_since {
            let last_seen = last_seen.ok_or(RemoteHostConnectionError::NeverSeen)?;
            if disconnected_since < last_seen {
                return Err(RemoteHostConnectionError::DisconnectedBeforeLastSeen);
            }
        }
        Ok(Self {
            last_seen,
            disconnected_since,
        })
    }

    #[must_use]
    pub const fn last_seen(self) -> Option<RemoteHostTime> {
        self.last_seen
    }

    #[must_use]
    pub const fn disconnected_since(self) -> Option<RemoteHostTime> {
        self.disconnected_since
    }

    pub fn observe_success(&mut self, now: RemoteHostTime) {
        self.last_seen = Some(self.observation_time(now));
        self.disconnected_since = None;
    }

    pub fn observe_failure(&mut self, now: RemoteHostTime) {
        if self.last_seen.is_some() && self.disconnected_since.is_none() {
            self.disconnected_since = Some(self.observation_time(now));
        }
    }

    /// Whether clients learn something from this connection that `previous` did not tell them:
    /// the first contact, or an outage starting or ending. A later `last_seen` alone tells them
    /// nothing, since they show it only for hosts that are not answering, whose `last_seen` stays.
    #[must_use]
    pub fn differs_visibly_from(self, previous: Self) -> bool {
        self.disconnected_since != previous.disconnected_since
            || self.last_seen.is_some() != previous.last_seen.is_some()
    }

    /// Keeps a previously reachable host visible briefly; retries do not extend this period.
    #[must_use]
    pub fn disconnected_recently(self, now: RemoteHostTime) -> bool {
        const DISCONNECTED_VISIBLE_MILLIS: i64 = 8_000;
        self.disconnected_since.is_some_and(|disconnected| {
            now.0.saturating_sub(disconnected.0).max(0) < DISCONNECTED_VISIBLE_MILLIS
        })
    }

    fn observation_time(self, now: RemoteHostTime) -> RemoteHostTime {
        self.last_seen
            .into_iter()
            .chain(self.disconnected_since)
            .fold(now, RemoteHostTime::max)
    }
}

#[derive(Clone, Copy, Debug, Eq, Error, PartialEq)]
pub enum RemoteHostConnectionError {
    #[error("a remote host cannot disconnect before successful contact")]
    NeverSeen,
    #[error("a remote host cannot disconnect before its last successful contact")]
    DisconnectedBeforeLastSeen,
}

/// A configured host with its latest listing.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RemoteHostSessions {
    pub host: RemoteHost,
    pub listing: RemoteHostListing,
    pub connection: RemoteHostConnection,
}

/// Labels a remote session with its host, as `host: name`.
impl Display for HostSession {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        match &self.host {
            Some(host) => write!(formatter, "{host}: {}", self.name),
            None => write!(formatter, "{}", self.name),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn time(millis: i64) -> RemoteHostTime {
        RemoteHostTime::from_unix_millis(millis)
    }

    #[test]
    fn initial_failures_have_no_disconnect_history() {
        let mut connection = RemoteHostConnection::default();
        connection.observe_failure(time(1_000));
        connection.observe_failure(time(2_000));
        assert_eq!(connection.last_seen(), None);
        assert_eq!(connection.disconnected_since(), None);
        assert!(!connection.disconnected_recently(time(2_000)));
    }

    #[test]
    fn retries_do_not_extend_an_outage_and_recovery_starts_a_new_one() {
        let mut connection = RemoteHostConnection::default();
        connection.observe_success(time(1_000));
        connection.observe_failure(time(2_000));
        connection.observe_failure(time(9_000));
        assert_eq!(connection.last_seen(), Some(time(1_000)));
        assert_eq!(connection.disconnected_since(), Some(time(2_000)));
        assert!(connection.disconnected_recently(time(9_999)));
        assert!(!connection.disconnected_recently(time(10_000)));

        connection.observe_success(time(11_000));
        assert_eq!(connection.last_seen(), Some(time(11_000)));
        assert_eq!(connection.disconnected_since(), None);
        assert!(!connection.disconnected_recently(time(11_000)));
        connection.observe_failure(time(12_000));
        assert_eq!(connection.disconnected_since(), Some(time(12_000)));
        assert!(connection.disconnected_recently(time(12_000)));
    }

    #[test]
    fn only_first_contact_and_outages_change_what_clients_show() {
        let never_seen = RemoteHostConnection::default();
        let mut connection = never_seen;
        connection.observe_success(time(1_000));
        assert!(connection.differs_visibly_from(never_seen));
        let seen = connection;
        connection.observe_success(time(16_000));
        assert!(!connection.differs_visibly_from(seen));
        let still_seen = connection;
        connection.observe_failure(time(31_000));
        assert!(connection.differs_visibly_from(still_seen));
        let failing = connection;
        connection.observe_failure(time(61_000));
        assert!(!connection.differs_visibly_from(failing));
        connection.observe_success(time(91_000));
        assert!(connection.differs_visibly_from(failing));
    }

    #[test]
    fn backward_clocks_preserve_order_and_extreme_timestamps_do_not_overflow() {
        let mut connection = RemoteHostConnection::default();
        connection.observe_success(time(1_000));
        connection.observe_failure(time(500));
        assert_eq!(connection.disconnected_since(), Some(time(1_000)));
        assert!(connection.disconnected_recently(time(0)));
        connection.observe_success(time(250));
        assert_eq!(connection.last_seen(), Some(time(1_000)));
        assert_eq!(connection.disconnected_since(), None);

        let connection =
            RemoteHostConnection::try_new(Some(time(i64::MIN)), Some(time(i64::MIN))).unwrap();
        assert!(!connection.disconnected_recently(time(i64::MAX)));
    }

    #[test]
    fn connection_construction_rejects_impossible_outages() {
        assert_eq!(
            RemoteHostConnection::try_new(None, Some(time(10))),
            Err(RemoteHostConnectionError::NeverSeen)
        );
        assert_eq!(
            RemoteHostConnection::try_new(Some(time(10)), Some(time(9))),
            Err(RemoteHostConnectionError::DisconnectedBeforeLastSeen)
        );
        assert!(RemoteHostConnection::try_new(Some(time(10)), Some(time(10))).is_ok());
    }

    #[test]
    fn hosts_accept_ssh_aliases_and_reject_option_like_or_separator_text() {
        for alias in ["notebook", "build-box.lan", "dev_2", "ops@relay", "a"] {
            assert_eq!(
                RemoteHost::try_new(alias.to_owned()).unwrap().as_ref(),
                alias
            );
        }
        for alias in [
            String::new(),
            "-oProxyCommand=evil".to_owned(),
            "host:22".to_owned(),
            "two words".to_owned(),
            "host\n".to_owned(),
            "hôte".to_owned(),
            "x".repeat(254),
        ] {
            assert!(RemoteHost::try_new(alias.clone()).is_err(), "{alias:?}");
        }
        assert!(RemoteHost::try_new("x".repeat(253)).is_ok());
    }

    #[test]
    fn remote_sessions_are_labelled_with_their_host() {
        let name = SessionName::try_new("alpha-2".to_owned()).unwrap();
        let host = RemoteHost::try_new("notebook".to_owned()).unwrap();
        assert_eq!(HostSession::local(name.clone()).to_string(), "alpha-2");
        let remote = HostSession::remote(host, name.clone());
        assert_eq!(remote.to_string(), "notebook: alpha-2");
        assert_ne!(remote, HostSession::local(name.clone()));
        for session in [remote, HostSession::local(name)] {
            assert_eq!(HostSession::from_key(&session.key()), Some(session));
        }
        assert_eq!(HostSession::from_key("notebook:bad.name"), None);
    }
}
