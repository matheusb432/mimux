//! A project as a person names it in configuration: by its ID in any case, or by its name.

use std::fmt;

use thiserror::Error;

use crate::{ProjectId, ProjectName};

/// Names a project by its ID, which [`ProjectId::try_new`] reads in any case, or else by its
/// name, compared case-insensitively.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ProjectReference {
    text: String,
    /// The project ID the text spells, when it spells one.
    id: Option<ProjectId>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Error)]
#[error("a project reference names a project ID or name and cannot be empty")]
pub struct ProjectReferenceError;

impl ProjectReference {
    pub fn try_new(mut value: String) -> Result<Self, ProjectReferenceError> {
        crate::text::trim(&mut value);
        if value.is_empty() {
            return Err(ProjectReferenceError);
        }
        let id = ProjectId::try_new(value.clone()).ok();
        Ok(Self { text: value, id })
    }

    /// The project ID the reference spells, such as `ORCA` for `orca`.
    #[must_use]
    pub const fn id(&self) -> Option<&ProjectId> {
        self.id.as_ref()
    }

    /// Whether the reference spells `name`, ignoring case.
    #[must_use]
    pub fn names(&self, name: &ProjectName) -> bool {
        self.text
            .chars()
            .flat_map(char::to_lowercase)
            .eq(name.as_ref().chars().flat_map(char::to_lowercase))
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.text
    }
}

impl fmt::Display for ProjectReference {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reference(text: &str) -> ProjectReference {
        ProjectReference::try_new(text.to_owned()).unwrap()
    }

    fn name(text: &str) -> ProjectName {
        ProjectName::try_new(text.to_owned()).unwrap()
    }

    #[test]
    fn a_reference_spells_an_id_in_any_case_and_names_ignoring_case() {
        let short = reference(" orca ");
        assert_eq!(short.as_str(), "orca");
        assert_eq!(short.id().map(AsRef::as_ref), Some("ORCA"));
        assert!(short.names(&name("OrCa")));
        assert!(!short.names(&name("sea-notes")));

        let long = reference("Deep-Notes");
        assert_eq!(long.id(), None, "IDs are two to four letters");
        assert!(long.names(&name("deep-notes")));
        assert!(reference("ÉTÉ").names(&name("été")));

        for empty in ["", "   "] {
            assert_eq!(
                ProjectReference::try_new(empty.to_owned()),
                Err(ProjectReferenceError)
            );
        }
    }
}
