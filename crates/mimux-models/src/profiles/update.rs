use super::{ProfileId, ProfileName};
use crate::ProjectId;

/// Replaces a value while it still is what the editor last read.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ObservedChange<T> {
    pub observed: T,
    pub replacement: T,
}

/// One update to a profile's name, its ordered projects, or both, which apply together or not at
/// all. The server refuses an update that selects neither.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ProfileUpdate {
    pub profile_id: ProfileId,
    pub name: Option<ObservedChange<ProfileName>>,
    pub projects: Option<ObservedChange<Vec<ProjectId>>>,
}

impl ProfileUpdate {
    #[must_use]
    pub const fn rename(profile_id: ProfileId, name: ObservedChange<ProfileName>) -> Self {
        Self {
            profile_id,
            name: Some(name),
            projects: None,
        }
    }

    #[must_use]
    pub const fn replace_projects(
        profile_id: ProfileId,
        projects: ObservedChange<Vec<ProjectId>>,
    ) -> Self {
        Self {
            profile_id,
            name: None,
            projects: Some(projects),
        }
    }
}
