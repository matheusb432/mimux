//! The catalogue fields a project carries beside its terminal and file settings: where its
//! repository lives, whether it is personal or work, its groups, and how it left the active set.

use std::{collections::BTreeSet, fmt};

use thiserror::Error;

/// Whether a project is personal or work; independent of its directory.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum ProjectAffiliation {
    #[default]
    Personal,
    Work,
}

impl ProjectAffiliation {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Personal => "personal",
            Self::Work => "work",
        }
    }
}

impl TryFrom<&str> for ProjectAffiliation {
    type Error = ProjectAffiliationError;

    fn try_from(value: &str) -> Result<Self, Self::Error> {
        match value {
            "personal" => Ok(Self::Personal),
            "work" => Ok(Self::Work),
            _ => Err(ProjectAffiliationError {
                value: value.to_owned(),
            }),
        }
    }
}

impl fmt::Display for ProjectAffiliation {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

#[derive(Clone, Debug, Error, Eq, PartialEq)]
#[error("invalid project affiliation: {value}; expected personal or work")]
pub struct ProjectAffiliationError {
    value: String,
}

/// Whether `mimux project deliver` sends this box's build of the project to the other boxes.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub enum ProjectBuildDelivery {
    #[default]
    On,
    Off,
}

impl ProjectBuildDelivery {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::On => "on",
            Self::Off => "off",
        }
    }
}

impl TryFrom<&str> for ProjectBuildDelivery {
    type Error = ProjectBuildDeliveryError;

    fn try_from(value: &str) -> Result<Self, Self::Error> {
        match value {
            "on" => Ok(Self::On),
            "off" => Ok(Self::Off),
            _ => Err(ProjectBuildDeliveryError {
                value: value.to_owned(),
            }),
        }
    }
}

impl fmt::Display for ProjectBuildDelivery {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

#[derive(Clone, Debug, Error, Eq, PartialEq)]
#[error("invalid project build delivery: {value}; expected on or off")]
pub struct ProjectBuildDeliveryError {
    value: String,
}

/// How a paused project was selected: by its ID, which only a resume by ID ends, or by its
/// affiliation, which a resume by affiliation ends too.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum ProjectPauseSelector {
    Id,
    Affiliation,
}

impl ProjectPauseSelector {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Id => "id",
            Self::Affiliation => "affiliation",
        }
    }
}

impl TryFrom<&str> for ProjectPauseSelector {
    type Error = ProjectPauseSelectorError;

    fn try_from(value: &str) -> Result<Self, Self::Error> {
        match value {
            "id" => Ok(Self::Id),
            "affiliation" => Ok(Self::Affiliation),
            _ => Err(ProjectPauseSelectorError {
                value: value.to_owned(),
            }),
        }
    }
}

#[derive(Clone, Debug, Error, Eq, PartialEq)]
#[error("invalid project pause selector: {value}")]
pub struct ProjectPauseSelectorError {
    value: String,
}

/// Where a project's repository is fetched from, as Git names it.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct ProjectGitRemote(String);

impl ProjectGitRemote {
    pub fn try_new(mut value: String) -> Result<Self, ProjectGitRemoteError> {
        crate::text::trim(&mut value);
        if value.is_empty() {
            return Err(ProjectGitRemoteError::Empty);
        }
        Ok(Self(value))
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for ProjectGitRemote {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

#[derive(Clone, Debug, Error, Eq, PartialEq)]
pub enum ProjectGitRemoteError {
    #[error("a project's git remote must not be empty")]
    Empty,
}

/// Names one group a project belongs to.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct ProjectGroupName(String);

impl ProjectGroupName {
    pub fn try_new(mut value: String) -> Result<Self, ProjectGroupNameError> {
        crate::text::trim(&mut value);
        if value.is_empty() {
            return Err(ProjectGroupNameError::Empty);
        }
        Ok(Self(value))
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for ProjectGroupName {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

#[derive(Clone, Debug, Error, Eq, PartialEq)]
pub enum ProjectGroupNameError {
    #[error("a project group name must not be empty")]
    Empty,
}

/// Maximum number of groups one project belongs to.
pub const PROJECT_GROUPS_MAX: usize = 64;

/// The distinct groups a project belongs to, in name order.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ProjectGroups(BTreeSet<ProjectGroupName>);

impl ProjectGroups {
    pub fn try_new(values: Vec<String>) -> Result<Self, ProjectGroupsError> {
        let mut groups = BTreeSet::new();
        for value in values {
            groups.insert(ProjectGroupName::try_new(value)?);
            if groups.len() > PROJECT_GROUPS_MAX {
                return Err(ProjectGroupsError::TooMany {
                    maximum: PROJECT_GROUPS_MAX,
                });
            }
        }
        Ok(Self(groups))
    }

    pub fn iter(&self) -> impl ExactSizeIterator<Item = &ProjectGroupName> {
        self.0.iter()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// The group names in name order.
    #[must_use]
    pub fn to_strings(&self) -> Vec<String> {
        self.0.iter().map(ToString::to_string).collect()
    }
}

#[derive(Clone, Debug, Error, Eq, PartialEq)]
pub enum ProjectGroupsError {
    #[error(transparent)]
    Invalid(#[from] ProjectGroupNameError),
    #[error("a project may belong to at most {maximum} groups")]
    TooMany { maximum: usize },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn affiliation_and_pause_selector_round_trip_their_stored_names() {
        for affiliation in [ProjectAffiliation::Personal, ProjectAffiliation::Work] {
            assert_eq!(
                ProjectAffiliation::try_from(affiliation.as_str()),
                Ok(affiliation)
            );
        }
        assert_eq!(ProjectAffiliation::default(), ProjectAffiliation::Personal);
        assert!(ProjectAffiliation::try_from("Work").is_err());
        for selector in [ProjectPauseSelector::Id, ProjectPauseSelector::Affiliation] {
            assert_eq!(
                ProjectPauseSelector::try_from(selector.as_str()),
                Ok(selector)
            );
        }
    }

    #[test]
    fn git_remotes_and_group_names_are_trimmed_and_nonempty() {
        assert_eq!(
            ProjectGitRemote::try_new(" git@example.com:me/app.git ".to_owned())
                .unwrap()
                .as_str(),
            "git@example.com:me/app.git"
        );
        assert!(ProjectGitRemote::try_new("  ".to_owned()).is_err());
        assert!(ProjectGroupName::try_new("\t".to_owned()).is_err());
    }

    #[test]
    fn groups_are_a_sorted_set_of_at_most_the_maximum() {
        let groups =
            ProjectGroups::try_new([" rust", "games", "rust "].map(str::to_owned).to_vec())
                .unwrap();
        assert_eq!(groups.to_strings(), ["games", "rust"]);
        let too_many = (0..=PROJECT_GROUPS_MAX)
            .map(|index| format!("g{index}"))
            .collect();
        assert_eq!(
            ProjectGroups::try_new(too_many),
            Err(ProjectGroupsError::TooMany {
                maximum: PROJECT_GROUPS_MAX
            })
        );
        let repeated = (0..=PROJECT_GROUPS_MAX)
            .map(|_| "same".to_owned())
            .collect();
        assert_eq!(ProjectGroups::try_new(repeated).unwrap().len(), 1);
    }
}
