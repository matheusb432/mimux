//! The machine-local default set of projects that batch workflows and the terminal UI cover.

use serde::{Deserialize, Serialize};

use super::catalogue::{PROJECTS_MAX, ProjectCollectionError, ProjectId};

/// Project IDs in ascending order, without duplicates, that callers cover unless they name projects
/// or ask for all of them. IDs need not belong to this machine's catalogue.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectScope(Vec<ProjectId>);

impl ProjectScope {
    pub fn try_new(mut ids: Vec<ProjectId>) -> Result<Self, ProjectCollectionError> {
        if ids.is_empty() {
            return Err(ProjectCollectionError::Empty);
        }
        if ids.len() > usize::from(PROJECTS_MAX) {
            return Err(ProjectCollectionError::TooMany);
        }
        ids.sort();
        if ids.windows(2).any(|pair| pair[0] == pair[1]) {
            return Err(ProjectCollectionError::Duplicate);
        }
        Ok(Self(ids))
    }

    #[must_use]
    pub fn as_slice(&self) -> &[ProjectId] {
        &self.0
    }

    #[must_use]
    pub fn contains(&self, id: &ProjectId) -> bool {
        self.0.binary_search(id).is_ok()
    }
}

/// Whether a project query applies the machine's default project scope.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ProjectScopeFilter {
    /// Cover the default scope's projects, or every project when no scope is set.
    #[default]
    DefaultScope,
    /// Cover only the default scope's projects, refusing when no scope is set.
    DefaultScopeOnly,
    /// Cover every project, ignoring the default scope.
    All,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(values: &[&str]) -> Vec<ProjectId> {
        values
            .iter()
            .map(|value| ProjectId::try_new(*value).unwrap())
            .collect()
    }

    #[test]
    fn scope_sorts_its_ids_and_answers_membership() {
        let scope = ProjectScope::try_new(ids(&["WEB", "API", "DOCS"])).unwrap();

        assert_eq!(scope.as_slice(), ids(&["API", "DOCS", "WEB"]));
        assert!(scope.contains(&ProjectId::try_new("DOCS").unwrap()));
        assert!(!scope.contains(&ProjectId::try_new("CLI").unwrap()));
    }

    #[test]
    fn scope_rejects_empty_duplicate_and_oversized_sets() {
        assert!(matches!(
            ProjectScope::try_new(Vec::new()),
            Err(ProjectCollectionError::Empty)
        ));
        assert!(matches!(
            ProjectScope::try_new(ids(&["API", "WEB", "API"])),
            Err(ProjectCollectionError::Duplicate)
        ));
        assert!(matches!(
            ProjectScope::try_new(vec![
                ProjectId::try_new("API").unwrap();
                usize::from(PROJECTS_MAX) + 1
            ]),
            Err(ProjectCollectionError::TooMany)
        ));
    }
}
