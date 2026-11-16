//! The names herdr-core accepts for its terminals.

use mimux_models::SessionName;

/// Letters, after the first digit, that herdr-core writes in terminal ids such as `t1b`.
const TERMINAL_ID_SYMBOLS: &[u8] = b"0123456789bcdfghjkmnpqrstvwxyz";
const TERMINAL_NAME_BYTES_MAX: usize = 32;

/// A session name that herdr-core also accepts as the name of a terminal: 1-32 lowercase ASCII
/// letters, digits, `-`, and `_`, starting with a letter or digit and not shaped like a terminal
/// id such as `t7`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct HerdrTerminalName(String);

impl HerdrTerminalName {
    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Debug, thiserror::Error)]
#[error("herdr-core cannot name a terminal {0}")]
pub(crate) struct HerdrTerminalNameError(SessionName);

impl TryFrom<&SessionName> for HerdrTerminalName {
    type Error = HerdrTerminalNameError;

    fn try_from(name: &SessionName) -> Result<Self, Self::Error> {
        let raw = name.as_ref();
        let starts_with_letter_or_digit = raw
            .bytes()
            .next()
            .is_some_and(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit());
        // A session name holds only ASCII letters, digits, `_`, and `-`.
        if !starts_with_letter_or_digit
            || raw.len() > TERMINAL_NAME_BYTES_MAX
            || raw.bytes().any(|byte| byte.is_ascii_uppercase())
            || is_terminal_id_shaped(raw)
        {
            return Err(HerdrTerminalNameError(name.clone()));
        }
        Ok(Self(raw.to_owned()))
    }
}

/// herdr-core reads a name shaped like an id as that id, whether or not the terminal exists.
fn is_terminal_id_shaped(raw: &str) -> bool {
    let Some(rest) = raw.strip_prefix('t') else {
        return false;
    };
    rest.bytes()
        .next()
        .is_some_and(|byte| matches!(byte, b'1'..=b'9'))
        && rest.bytes().all(|byte| TERMINAL_ID_SYMBOLS.contains(&byte))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn terminal_name(raw: &str) -> Option<String> {
        HerdrTerminalName::try_from(&SessionName::try_new(raw.to_owned()).unwrap())
            .ok()
            .map(|name| name.as_str().to_owned())
    }

    #[test]
    fn lowercase_names_up_to_32_bytes_are_terminal_names() {
        for raw in [
            "work", "mimux-2", "ask_pwf", "0day", "t", "t0", "tea", "t1a",
        ] {
            assert_eq!(terminal_name(raw).as_deref(), Some(raw));
        }
        assert!(terminal_name(&"a".repeat(32)).is_some());
    }

    #[test]
    fn names_herdr_core_refuses_or_reads_as_ids_are_not_terminal_names() {
        for raw in ["Work", "-work", "_work", "t7", "t1b", "t90z"] {
            assert_eq!(terminal_name(raw), None, "{raw}");
        }
        assert_eq!(terminal_name(&"a".repeat(33)), None);
    }
}
