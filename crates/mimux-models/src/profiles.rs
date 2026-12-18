use std::{
    collections::HashSet,
    fmt::{self, Display, Formatter},
    str::FromStr,
};

use nutype::nutype;
use thiserror::Error;

use crate::ProjectId;

pub mod appearance;
mod project_order;
mod projects_draft;
pub mod update;

use appearance::ProfileAppearance;
pub use project_order::{ProjectBeside, move_project_beside};
pub use projects_draft::{
    PROFILE_PROJECTS_MAX, ProfileProjectChoice, ProfileProjectMembership, ProfileProjectsDraft,
    ProfileProjectsDraftError,
};

use crate::terminal_layout::TerminalLayoutId;

/// Identifies a profile independently of its mutable name.
#[nutype(
    validate(greater = 0),
    derive(
        FromStr, Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, AsRef, Display,
    )
)]
pub struct ProfileId(i64);

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum ProfileFileFilter {
    #[default]
    ProfileProjects,
    AllFiles,
}

impl ProfileFileFilter {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ProfileProjects => "profile_projects",
            Self::AllFiles => "all_files",
        }
    }
}

impl Display for ProfileFileFilter {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

impl FromStr for ProfileFileFilter {
    type Err = ProfileFileFilterError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "profile_projects" => Ok(Self::ProfileProjects),
            "all_files" => Ok(Self::AllFiles),
            _ => Err(ProfileFileFilterError::Invalid {
                value: value.to_string(),
            }),
        }
    }
}

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct ProfileName(String);

impl ProfileName {
    pub fn try_new(mut value: String) -> Result<Self, ProfileNameError> {
        crate::text::trim(&mut value);
        if value.is_empty() {
            return Err(ProfileNameError::Blank);
        }

        Ok(Self(value))
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl Display for ProfileName {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

impl TryFrom<String> for ProfileName {
    type Error = ProfileNameError;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::try_new(value)
    }
}

impl From<ProfileName> for String {
    fn from(value: ProfileName) -> Self {
        value.0
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ProjectMoveDirection {
    Up,
    Down,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ProfileProject {
    id: ProjectId,
}

impl ProfileProject {
    #[must_use]
    pub const fn new(id: ProjectId) -> Self {
        Self { id }
    }

    #[must_use]
    pub fn id(&self) -> &ProjectId {
        &self.id
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Profile {
    id: ProfileId,
    name: ProfileName,
    projects: Box<[ProfileProject]>,
    project_count: usize,
    file_filter: ProfileFileFilter,
    appearance: ProfileAppearance,
    terminal_layout: Option<TerminalLayoutId>,
    shared_id: Option<crate::workspace::ProfileSharedId>,
}

impl Profile {
    pub fn try_new(
        id: ProfileId,
        name: ProfileName,
        projects: impl IntoIterator<Item = ProjectId>,
        file_filter: ProfileFileFilter,
        appearance: ProfileAppearance,
    ) -> Result<Self, ProfileError> {
        let projects = projects
            .into_iter()
            .map(ProfileProject::new)
            .collect::<Box<[_]>>();

        let mut project_ids = HashSet::with_capacity(projects.len());
        if let Some(project) = projects
            .iter()
            .find(|project| !project_ids.insert(project.id()))
        {
            return Err(ProfileError::DuplicateProject(project.id().clone()));
        }

        Ok(Self {
            id,
            name,
            project_count: projects.len(),
            projects,
            file_filter,
            appearance,
            terminal_layout: None,
            shared_id: None,
        })
    }

    /// The profile under the identity every box gives it, which a server reports beside the ID
    /// its own database numbers it by.
    #[must_use]
    pub fn with_shared_id(mut self, shared_id: Option<crate::workspace::ProfileSharedId>) -> Self {
        self.shared_id = shared_id;
        self
    }

    /// The identity every box gives the profile; absent from servers that predate it.
    #[must_use]
    pub const fn shared_id(&self) -> Option<&crate::workspace::ProfileSharedId> {
        self.shared_id.as_ref()
    }

    #[must_use]
    pub const fn with_terminal_layout(mut self, layout: Option<TerminalLayoutId>) -> Self {
        self.terminal_layout = layout;
        self
    }

    #[must_use]
    pub const fn terminal_layout(&self) -> Option<TerminalLayoutId> {
        self.terminal_layout
    }

    #[must_use]
    pub const fn id(&self) -> ProfileId {
        self.id
    }

    #[must_use]
    pub fn name(&self) -> &ProfileName {
        &self.name
    }

    #[must_use]
    pub fn projects(&self) -> &[ProfileProject] {
        &self.projects
    }

    /// Memberships that use profile capacity, including projects hidden from `projects()`.
    #[must_use]
    pub const fn project_count(&self) -> usize {
        self.project_count
    }

    pub fn try_with_project_count(mut self, project_count: usize) -> Result<Self, ProfileError> {
        if project_count < self.projects.len() {
            return Err(ProfileError::ProjectCountBelowVisible);
        }
        self.project_count = project_count;
        Ok(self)
    }

    #[must_use]
    pub const fn file_filter(&self) -> ProfileFileFilter {
        self.file_filter
    }

    #[must_use]
    pub const fn appearance(&self) -> ProfileAppearance {
        self.appearance
    }
}

#[derive(Debug, Error)]
pub enum ProfileError {
    #[error("duplicate project in profile: {0}")]
    DuplicateProject(ProjectId),
    #[error("profile project count is less than the number of visible projects")]
    ProjectCountBelowVisible,
}

#[derive(Debug, Error)]
pub enum ProfileFileFilterError {
    #[error("invalid profile file filter: {value}")]
    Invalid { value: String },
}

#[derive(Debug, Error)]
pub enum ProfileNameError {
    #[error("profile name cannot be blank")]
    Blank,
}

#[cfg(test)]
mod tests {
    use super::{
        Profile, ProfileError, ProfileFileFilter, ProfileFileFilterError, ProfileId, ProfileName,
        ProfileNameError,
    };
    use crate::ProjectId;

    fn profile_name(value: &str) -> ProfileName {
        ProfileName::try_new(value.to_owned()).unwrap()
    }

    fn profile_id(value: i64) -> ProfileId {
        ProfileId::try_new(value).unwrap()
    }

    fn project_id(value: &str) -> ProjectId {
        ProjectId::try_new(value.to_owned()).unwrap()
    }

    #[test]
    fn profile_name_trims_and_rejects_blank_values() {
        assert_eq!(
            ProfileName::try_new(" work ".to_owned()).unwrap().as_str(),
            "work"
        );
        assert!(matches!(
            ProfileName::try_new(" \t ".to_owned()),
            Err(ProfileNameError::Blank)
        ));
    }

    #[test]
    fn profile_accepts_unique_ordered_projects() {
        let profile = Profile::try_new(
            profile_id(1),
            profile_name("work"),
            [project_id("ONE"), project_id("TWO")],
            ProfileFileFilter::ProfileProjects,
            crate::profiles::appearance::ProfileAppearance::try_new("folder-git-2", "#f47700")
                .unwrap(),
        )
        .unwrap();

        assert_eq!(profile.name().as_str(), "work");
        assert_eq!(
            profile
                .projects()
                .iter()
                .map(|project| project.id().as_ref())
                .collect::<Vec<_>>(),
            ["ONE", "TWO"]
        );
    }

    #[test]
    fn profile_file_filter_has_stable_storage_values() {
        assert_eq!(
            ProfileFileFilter::default(),
            ProfileFileFilter::ProfileProjects
        );
        assert_eq!(
            ProfileFileFilter::ProfileProjects.as_str(),
            "profile_projects"
        );
        assert_eq!(ProfileFileFilter::AllFiles.as_str(), "all_files");
        assert_eq!(
            "profile_projects".parse::<ProfileFileFilter>().unwrap(),
            ProfileFileFilter::ProfileProjects
        );
        assert!(matches!(
            "restricted".parse::<ProfileFileFilter>(),
            Err(ProfileFileFilterError::Invalid { value }) if value == "restricted"
        ));
    }

    #[test]
    fn profile_preserves_its_file_filter() {
        let profile = Profile::try_new(
            profile_id(1),
            profile_name("work"),
            Vec::new(),
            ProfileFileFilter::AllFiles,
            crate::profiles::appearance::ProfileAppearance::try_new("folder-git-2", "#f47700")
                .unwrap(),
        )
        .unwrap();

        assert_eq!(profile.file_filter(), ProfileFileFilter::AllFiles);
    }

    #[test]
    fn profile_rejects_duplicate_project_ids() {
        assert!(matches!(
            Profile::try_new(
                profile_id(1),
                profile_name("work"),
                [project_id("ONE"), project_id("one")],
                ProfileFileFilter::ProfileProjects,
                crate::profiles::appearance::ProfileAppearance::try_new("folder-git-2", "#f47700").unwrap(),
            ),
            Err(ProfileError::DuplicateProject(project_id)) if project_id.as_ref() == "ONE"
        ));
    }

    #[test]
    fn profile_id_requires_a_positive_database_identity() {
        assert!(ProfileId::try_new(0).is_err());
        assert!(ProfileId::try_new(1).is_ok());
    }
}
