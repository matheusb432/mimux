//! Boxes by the names that reach them over SSH.

use std::{
    fmt::{self, Display, Formatter},
    str::FromStr,
};

use thiserror::Error;

/// DNS names stop at 253 bytes, and SSH aliases are rarely longer than host names.
const REMOTE_HOST_BYTES_MAX: usize = 253;
/// A DNS label stops at 63 bytes, so a name made from a host name's first label keeps no more.
const HOST_NAME_LABEL_BYTES_MAX: usize = 63;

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

    /// Names a machine after its host name, as peers' SSH aliases often do: the host name's
    /// first DNS label, lowercased, with each run of other characters as one `-`, so
    /// `Desk.example.com` names `desk` and `My Laptop` names `my-laptop`. A label with no ASCII
    /// letter, digit, or `_` names none.
    #[must_use]
    pub fn from_host_name(host_name: &str) -> Option<Self> {
        let label = host_name
            .split_once('.')
            .map_or(host_name, |(label, _)| label);
        let mut name = String::with_capacity(label.len().min(HOST_NAME_LABEL_BYTES_MAX));
        for character in label.chars() {
            let character = character.to_ascii_lowercase();
            if character.is_ascii_alphanumeric() || character == '_' {
                name.push(character);
            } else if !name.is_empty() && !name.ends_with('-') {
                name.push('-');
            }
        }
        name.truncate(HOST_NAME_LABEL_BYTES_MAX);
        let name = name.trim_end_matches('-');
        Self::try_new(name.to_owned()).ok()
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

#[cfg(test)]
mod tests {
    use super::*;

    fn named_after(host_name: &str) -> Option<String> {
        MachineName::from_host_name(host_name).map(|name| name.to_string())
    }

    #[test]
    fn a_host_name_names_the_machine_by_its_first_label_in_lowercase() {
        assert_eq!(named_after("Desk.example.com").as_deref(), Some("desk"));
        assert_eq!(
            named_after("DESKTOP-AB12CD").as_deref(),
            Some("desktop-ab12cd")
        );
        assert_eq!(named_after("build_box").as_deref(), Some("build_box"));
    }

    #[test]
    fn a_host_name_folds_each_run_of_other_characters_into_one_hyphen() {
        assert_eq!(named_after("My  Laptop").as_deref(), Some("my-laptop"));
        assert_eq!(named_after("--café box--").as_deref(), Some("caf-box"));
    }

    #[test]
    fn a_host_name_keeps_at_most_one_dns_label_of_characters() {
        let name = named_after(&"a".repeat(100)).unwrap();

        assert_eq!(name, "a".repeat(HOST_NAME_LABEL_BYTES_MAX));
    }

    #[test]
    fn a_host_name_without_a_usable_character_names_no_machine() {
        for host_name in ["", ".example.com", "ñ", "--"] {
            assert_eq!(named_after(host_name), None, "{host_name:?}");
        }
    }
}
