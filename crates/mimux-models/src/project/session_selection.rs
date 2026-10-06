use std::collections::HashSet;

use crate::SessionName;

/// A non-empty selection of distinct project session identities.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ProjectTerminalSessionSelection(Vec<SessionName>);

impl ProjectTerminalSessionSelection {
    pub fn try_new(values: Vec<SessionName>) -> Result<Self, ProjectTerminalSessionSelectionError> {
        if values.is_empty() {
            return Err(ProjectTerminalSessionSelectionError::Empty);
        }
        let mut unique = HashSet::with_capacity(values.len());
        if let Some(name) = values.iter().find(|name| !unique.insert(*name)) {
            return Err(ProjectTerminalSessionSelectionError::Duplicate {
                session_name: name.clone(),
            });
        }
        Ok(Self(values))
    }

    #[must_use]
    pub fn as_slice(&self) -> &[SessionName] {
        &self.0
    }
}

#[derive(Debug, thiserror::Error)]
pub enum ProjectTerminalSessionSelectionError {
    #[error("at least one terminal session must be selected")]
    Empty,
    #[error("terminal session is selected more than once: {session_name}")]
    Duplicate { session_name: SessionName },
}
