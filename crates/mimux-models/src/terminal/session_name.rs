//! Exact multiplexer identities and explicit normalization for new session names.

use std::{
    fmt::{self, Display, Formatter},
    str::FromStr,
};

use thiserror::Error;

/// A non-empty multiplexer identity containing only ASCII letters, digits, `_`, and `-`.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct SessionName(String);

impl SessionName {
    pub fn try_new(value: String) -> Result<Self, SessionNameError> {
        if value.is_empty()
            || !value
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
        {
            return Err(SessionNameError);
        }
        Ok(Self(value))
    }

    /// Normalizes user input only when creating a new session identity.
    pub fn normalize(mut value: String) -> Result<Self, SessionNameError> {
        crate::text::trim(&mut value);
        let mut position = 0;
        while position < value.len() {
            let character = value[position..].chars().next().unwrap_or('_');
            if character.is_ascii_alphanumeric() || matches!(character, '_' | '-') {
                position += 1;
            } else {
                value.replace_range(position..position + character.len_utf8(), "_");
                position += 1;
            }
        }
        Self::try_new(value)
    }

    #[must_use]
    pub fn into_inner(self) -> String {
        self.0
    }

    pub(crate) fn from_project_suffix(
        canonical_session_name: &crate::ProjectMuxSessionName,
        index: u32,
    ) -> Self {
        Self(format!("{canonical_session_name}-{index}"))
    }

    pub(crate) fn from_project_tool_suffix(
        canonical_session_name: &crate::ProjectMuxSessionName,
        tool: crate::terminal_activity::TerminalTool,
    ) -> Self {
        Self(format!("{canonical_session_name}-{tool}"))
    }

    pub(crate) fn from_scratch_suffix(base: &Self, index: u32) -> Self {
        Self(format!("{base}-{index}"))
    }

    /// `session` after `prefix`, a fixed run of session-name characters.
    pub(crate) fn from_companion_prefix(prefix: &'static str, session: &Self) -> Self {
        Self(format!("{prefix}{session}"))
    }

    /// `name`, or `name-<project>` for a project's. Callers pass a fixed `name` of session-name
    /// characters; a project's canonical session name holds only such characters.
    pub(crate) fn from_fixed_name(
        name: &'static str,
        project: Option<&crate::ProjectMuxSessionName>,
    ) -> Self {
        Self(project.map_or_else(|| name.to_owned(), |project| format!("{name}-{project}")))
    }
}

impl AsRef<str> for SessionName {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl Display for SessionName {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl TryFrom<String> for SessionName {
    type Error = SessionNameError;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::try_new(value)
    }
}

impl FromStr for SessionName {
    type Err = SessionNameError;
    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Self::try_new(value.to_owned())
    }
}

impl From<SessionName> for String {
    fn from(value: SessionName) -> Self {
        value.0
    }
}

impl From<crate::ProjectMuxSessionName> for SessionName {
    fn from(value: crate::ProjectMuxSessionName) -> Self {
        Self(value.into_inner())
    }
}

#[derive(Debug, Error)]
#[error("terminal session name must be non-empty ASCII letters, digits, underscores, or hyphens")]
pub struct SessionNameError;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitizes_unsafe_chars() {
        let n = SessionName::normalize("my session.x:y".to_string()).unwrap();
        assert_eq!(n.as_ref(), "my_session_x_y");
    }

    #[test]
    fn rejects_empty_identity() {
        assert!(SessionName::try_new(String::new()).is_err());
    }

    #[test]
    fn accepts_only_the_typed_project_session_conversion() {
        let project_session =
            crate::ProjectMuxSessionName::try_new("loom-tools".to_owned()).unwrap();

        let session = SessionName::from(project_session);

        assert_eq!(session.as_ref(), "loom-tools");
    }
}
