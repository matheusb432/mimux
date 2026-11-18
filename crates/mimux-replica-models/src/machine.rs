//! Boxes by the names that reach them over SSH.

use std::{
    fmt::{self, Display, Formatter},
    str::FromStr,
};

use thiserror::Error;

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

/// A machine by the name its `[remote] name` gives it, such as `tower`, which every other
/// machine's SSH alias for it repeats, so it names the same machine on every machine.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct MachineName(RemoteHost);

impl MachineName {
    pub fn try_new(value: String) -> Result<Self, RemoteHostError> {
        RemoteHost::try_new(value).map(Self)
    }

    /// The alias other machines reach this machine by.
    #[must_use]
    pub const fn as_remote_host(&self) -> &RemoteHost {
        &self.0
    }
}

impl AsRef<str> for MachineName {
    fn as_ref(&self) -> &str {
        self.0.as_ref()
    }
}

impl FromStr for MachineName {
    type Err = RemoteHostError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Self::try_new(value.to_owned())
    }
}

impl Display for MachineName {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        self.0.fmt(formatter)
    }
}
