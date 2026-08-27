//! The multiplexer session name value object: sanitize once at the edge, then
//! the rest of the system trusts it.

use std::fmt::{self, Display, Formatter};

use thiserror::Error;

/// A multiplexer session name. The multiplexer forbids whitespace and path
/// separators, so we map anything outside `[A-Za-z0-9_-]` to `_` and reject an
/// empty result.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct SessionName(String);

impl SessionName {
    pub fn try_new(raw: impl Into<String>) -> Result<Self, SessionNameError> {
        let raw = raw.into();
        let value = sanitize_name(&raw);
        if value.is_empty() {
            return Err(SessionNameError);
        }
        Ok(Self(value))
    }

    pub(crate) fn from_project_suffix(
        canonical_session_name: &crate::ProjectMuxSessionName,
        suffix: usize,
    ) -> Self {
        Self(format!("{canonical_session_name}-{suffix}"))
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
#[error("terminal session name cannot be empty")]
pub struct SessionNameError;

fn sanitize_name(raw: &str) -> String {
    raw.trim()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitizes_unsafe_chars() {
        let n = SessionName::try_new("my session.x:y".to_string()).unwrap();
        assert_eq!(n.as_ref(), "my_session_x_y");
    }

    #[test]
    fn rejects_empty_after_sanitize() {
        assert!(SessionName::try_new(String::new()).is_err());
    }

    #[test]
    fn accepts_only_the_typed_project_session_conversion() {
        let project_session = crate::ProjectMuxSessionName::try_new("loom-tools").unwrap();

        let session = SessionName::from(project_session);

        assert_eq!(session.as_ref(), "loom-tools");
    }
}
