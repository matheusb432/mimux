//! The quake window's vocabulary: the projects it opens at launch and where it docks.

pub mod placement;

use thiserror::Error;

use crate::{ProjectReference, ProjectReferenceError};

/// Startup projects one configuration lists, as many as the quake holds sessions.
pub const QUAKE_STARTUP_PROJECTS_MAX: usize = 16;

/// The projects the quake opens at launch, in configuration order; empty when none are
/// configured.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct QuakeStartupProjects(Vec<ProjectReference>);

#[derive(Clone, Debug, Eq, PartialEq, Error)]
pub enum QuakeStartupProjectsError {
    #[error("the quake opens at most {QUAKE_STARTUP_PROJECTS_MAX} startup projects")]
    TooMany,
    #[error(transparent)]
    Reference(#[from] ProjectReferenceError),
}

impl QuakeStartupProjects {
    pub fn try_new(
        entries: impl IntoIterator<Item = String>,
    ) -> Result<Self, QuakeStartupProjectsError> {
        let mut references = Vec::new();
        for entry in entries {
            if references.len() == QUAKE_STARTUP_PROJECTS_MAX {
                return Err(QuakeStartupProjectsError::TooMany);
            }
            references.push(ProjectReference::try_new(entry)?);
        }
        Ok(Self(references))
    }

    #[must_use]
    pub fn as_slice(&self) -> &[ProjectReference] {
        &self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn startup_projects_keep_their_order_up_to_the_quake_s_bound() {
        let projects =
            QuakeStartupProjects::try_new(["orca".to_owned(), " deep-notes ".to_owned()]).unwrap();
        let texts: Vec<_> = projects
            .as_slice()
            .iter()
            .map(ProjectReference::as_str)
            .collect();
        assert_eq!(texts, ["orca", "deep-notes"]);

        let at_bound = (0..QUAKE_STARTUP_PROJECTS_MAX).map(|index| format!("project-{index}"));
        assert!(QuakeStartupProjects::try_new(at_bound).is_ok());
        let past_bound = (0..=QUAKE_STARTUP_PROJECTS_MAX).map(|index| format!("project-{index}"));
        assert_eq!(
            QuakeStartupProjects::try_new(past_bound),
            Err(QuakeStartupProjectsError::TooMany)
        );
        assert_eq!(
            QuakeStartupProjects::try_new([String::new()]),
            Err(QuakeStartupProjectsError::Reference(ProjectReferenceError))
        );
    }
}
