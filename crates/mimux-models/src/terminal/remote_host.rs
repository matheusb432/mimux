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
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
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

/// A configured host with its latest listing.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RemoteHostSessions {
    pub host: RemoteHost,
    pub listing: RemoteHostListing,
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
