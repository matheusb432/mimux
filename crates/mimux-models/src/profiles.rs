use std::{
    collections::HashSet,
    fmt::{self, Display, Formatter},
    str::FromStr,
};

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::{ProjectColor, ProjectId};

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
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

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, utoipa::ToSchema)]
#[serde(try_from = "String", into = "String")]
pub struct ProjectIcon(String);

impl Default for ProjectIcon {
    fn default() -> Self {
        Self("folder-git-2".to_string())
    }
}

impl ProjectIcon {
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn try_new(value: impl Into<String>) -> Result<Self, ProjectIconError> {
        let value = value.into();
        if is_lucide_icon_id(&value) {
            Ok(Self(value))
        } else {
            Err(ProjectIconError::InvalidId { value })
        }
    }
}

impl TryFrom<String> for ProjectIcon {
    type Error = ProjectIconError;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::try_new(value)
    }
}

impl From<ProjectIcon> for String {
    fn from(value: ProjectIcon) -> Self {
        value.0
    }
}

fn is_lucide_icon_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
        && !value.starts_with('-')
        && !value.ends_with('-')
        && !value.contains("--")
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ProjectAppearanceColor {
    Inherited(ProjectColor),
    Override(ProjectColor),
}

impl ProjectAppearanceColor {
    const fn effective(self) -> ProjectColor {
        match self {
            Self::Inherited(color) | Self::Override(color) => color,
        }
    }

    const fn override_color(self) -> Option<ProjectColor> {
        match self {
            Self::Inherited(_) => None,
            Self::Override(color) => Some(color),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ProjectAppearance {
    icon: ProjectIcon,
    color: ProjectAppearanceColor,
}

impl Default for ProjectAppearance {
    fn default() -> Self {
        Self::with_inherited_color(ProjectIcon::default(), ProjectColor::default())
    }
}

impl ProjectAppearance {
    #[must_use]
    pub const fn with_inherited_color(icon: ProjectIcon, color: ProjectColor) -> Self {
        Self {
            icon,
            color: ProjectAppearanceColor::Inherited(color),
        }
    }

    #[must_use]
    pub const fn with_color_override(icon: ProjectIcon, color: ProjectColor) -> Self {
        Self {
            icon,
            color: ProjectAppearanceColor::Override(color),
        }
    }

    #[must_use]
    pub fn icon(&self) -> &ProjectIcon {
        &self.icon
    }

    #[must_use]
    pub const fn color(&self) -> ProjectColor {
        self.color.effective()
    }

    #[must_use]
    pub const fn color_override(&self) -> Option<ProjectColor> {
        self.color.override_color()
    }

    #[must_use]
    pub fn with_icon(mut self, icon: ProjectIcon) -> Self {
        self.icon = icon;
        self
    }

    #[must_use]
    pub fn into_parts(self) -> (ProjectIcon, ProjectColor) {
        (self.icon, self.color.effective())
    }
}

#[derive(Clone, Debug, Deserialize, Eq, Hash, PartialEq, Serialize, utoipa::ToSchema)]
#[serde(try_from = "String", into = "String")]
pub struct ProfileName(String);

impl ProfileName {
    pub fn try_new(value: impl Into<String>) -> Result<Self, ProfileNameError> {
        let value = value.into().trim().to_string();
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

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize, utoipa::ToSchema)]
pub enum ProjectMoveDirection {
    Up,
    Down,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ProfileProject {
    id: ProjectId,
    appearance: ProjectAppearance,
}

impl ProfileProject {
    #[must_use]
    pub fn new(id: ProjectId, appearance: ProjectAppearance) -> Self {
        Self { id, appearance }
    }

    #[must_use]
    pub fn id(&self) -> &ProjectId {
        &self.id
    }

    #[must_use]
    pub fn appearance(&self) -> &ProjectAppearance {
        &self.appearance
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Profile {
    name: ProfileName,
    projects: Vec<ProfileProject>,
    file_filter: ProfileFileFilter,
}

impl Profile {
    pub fn try_new(
        name: ProfileName,
        projects: impl IntoIterator<Item = ProjectId>,
        file_filter: ProfileFileFilter,
    ) -> Result<Self, ProfileError> {
        Self::try_new_with_appearances(
            name,
            projects
                .into_iter()
                .map(|project_id| (project_id, ProjectAppearance::default())),
            file_filter,
        )
    }

    pub fn try_new_with_appearances(
        name: ProfileName,
        projects: impl IntoIterator<Item = (ProjectId, ProjectAppearance)>,
        file_filter: ProfileFileFilter,
    ) -> Result<Self, ProfileError> {
        let projects = projects
            .into_iter()
            .map(|(project_id, appearance)| ProfileProject::new(project_id, appearance))
            .collect::<Vec<_>>();

        let mut project_ids = HashSet::with_capacity(projects.len());
        if let Some(project) = projects
            .iter()
            .find(|project| !project_ids.insert(project.id()))
        {
            return Err(ProfileError::DuplicateProject(project.id().clone()));
        }

        Ok(Self {
            name,
            projects,
            file_filter,
        })
    }

    #[must_use]
    pub fn name(&self) -> &ProfileName {
        &self.name
    }

    #[must_use]
    pub fn projects(&self) -> &[ProfileProject] {
        &self.projects
    }

    #[must_use]
    pub fn project_appearance(&self, project_id: &ProjectId) -> Option<&ProjectAppearance> {
        self.projects
            .iter()
            .find(|project| project.id() == project_id)
            .map(ProfileProject::appearance)
    }

    #[must_use]
    pub const fn file_filter(&self) -> ProfileFileFilter {
        self.file_filter
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Profiles {
    active_profile_name: Option<ProfileName>,
    profiles: Vec<Profile>,
}

impl Profiles {
    pub fn try_new(
        active_profile_name: Option<ProfileName>,
        profiles: Vec<Profile>,
    ) -> Result<Self, ProfilesError> {
        let mut profile_names = HashSet::with_capacity(profiles.len());
        if let Some(profile) = profiles
            .iter()
            .find(|profile| !profile_names.insert(profile.name()))
        {
            return Err(ProfilesError::DuplicateProfile(profile.name().clone()));
        }

        if let Some(active_profile_name) = &active_profile_name
            && !profiles
                .iter()
                .any(|profile| profile.name == *active_profile_name)
        {
            return Err(ProfilesError::ActiveProfileNotFound(
                active_profile_name.clone(),
            ));
        }

        Ok(Self {
            active_profile_name,
            profiles,
        })
    }

    #[must_use]
    pub fn active_profile_name(&self) -> Option<&ProfileName> {
        self.active_profile_name.as_ref()
    }

    #[must_use]
    pub fn active_profile(&self) -> Option<&Profile> {
        self.active_profile_name
            .as_ref()
            .and_then(|active_profile_name| self.profile(active_profile_name))
    }

    #[must_use]
    pub fn profiles(&self) -> &[Profile] {
        &self.profiles
    }

    #[must_use]
    pub fn profile(&self, profile_name: &ProfileName) -> Option<&Profile> {
        self.profiles
            .iter()
            .find(|profile| profile.name == *profile_name)
    }
}

#[derive(Debug, Error)]
pub enum ProfileError {
    #[error("duplicate project in profile: {0}")]
    DuplicateProject(ProjectId),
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

#[derive(Debug, Error)]
pub enum ProjectIconError {
    #[error("invalid project icon ID: {value}")]
    InvalidId { value: String },
}

#[derive(Debug, Error)]
pub enum ProfilesError {
    #[error("duplicate profile: {0}")]
    DuplicateProfile(ProfileName),
    #[error("active profile does not exist: {0}")]
    ActiveProfileNotFound(ProfileName),
}

#[cfg(test)]
mod tests {
    use super::{
        Profile, ProfileError, ProfileFileFilter, ProfileFileFilterError, ProfileName,
        ProfileNameError, Profiles, ProfilesError, ProjectAppearance, ProjectIcon,
        ProjectIconError,
    };
    use crate::{ProjectColor, ProjectId};

    fn profile_name(value: &str) -> ProfileName {
        ProfileName::try_new(value).unwrap()
    }

    fn project_id(value: &str) -> ProjectId {
        ProjectId::try_new(value).unwrap()
    }

    #[test]
    fn profile_name_trims_and_rejects_blank_values() {
        assert_eq!(ProfileName::try_new(" work ").unwrap().as_str(), "work");
        assert!(matches!(
            ProfileName::try_new(" \t "),
            Err(ProfileNameError::Blank)
        ));
    }

    #[test]
    fn profile_accepts_unique_ordered_projects() {
        let profile = Profile::try_new(
            profile_name("work"),
            [project_id("ONE"), project_id("TWO")],
            ProfileFileFilter::ProfileProjects,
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
        assert_eq!(
            profile.project_appearance(profile.projects()[0].id()),
            Some(&ProjectAppearance::default())
        );
    }

    #[test]
    fn project_icon_accepts_lucide_ids() {
        assert_eq!(ProjectIcon::default().as_str(), "folder-git-2");
        assert_eq!(
            ProjectIcon::try_new("folder-git-2").unwrap().as_str(),
            "folder-git-2"
        );
        assert_eq!(ProjectIcon::try_new("heart").unwrap().as_str(), "heart");
    }

    #[test]
    fn project_icon_rejects_invalid_lucide_ids() {
        for invalid_icon in [
            "",
            "Not-Lucide",
            "not_a_lucide_icon",
            "-heart",
            "heart-",
            "heart--pulse",
            "not a lucide icon",
        ] {
            assert!(matches!(
                ProjectIcon::try_new(invalid_icon),
                Err(ProjectIconError::InvalidId { value }) if value == invalid_icon
            ));
        }
        let too_long_icon = "a".repeat(65);
        assert!(matches!(
            ProjectIcon::try_new(&too_long_icon),
            Err(ProjectIconError::InvalidId { value }) if value == too_long_icon
        ));
    }

    #[test]
    fn profile_preserves_project_specific_appearance() {
        let appearance = ProjectAppearance::with_color_override(
            ProjectIcon::try_new("database").unwrap(),
            ProjectColor::try_new("#39a89f").unwrap(),
        );
        let profile = Profile::try_new_with_appearances(
            profile_name("work"),
            [(project_id("ONE"), appearance.clone())],
            ProfileFileFilter::ProfileProjects,
        )
        .unwrap();

        assert_eq!(
            profile.project_appearance(profile.projects()[0].id()),
            Some(&appearance)
        );
    }

    #[test]
    fn project_appearance_distinguishes_inherited_colors_from_overrides() {
        let icon = ProjectIcon::try_new("database").unwrap();
        let inherited_color = crate::ProjectColor::try_new("#112233").unwrap();
        let override_color = crate::ProjectColor::try_new("#445566").unwrap();

        let inherited = ProjectAppearance::with_inherited_color(icon.clone(), inherited_color);
        assert_eq!(inherited.color(), inherited_color);
        assert_eq!(inherited.color_override(), None);

        let overridden = ProjectAppearance::with_color_override(icon, override_color);
        assert_eq!(overridden.color(), override_color);
        assert_eq!(overridden.color_override(), Some(override_color));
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
            profile_name("work"),
            Vec::new(),
            ProfileFileFilter::AllFiles,
        )
        .unwrap();

        assert_eq!(profile.file_filter(), ProfileFileFilter::AllFiles);
    }

    #[test]
    fn profile_rejects_duplicate_project_ids() {
        assert!(matches!(
            Profile::try_new(
                profile_name("work"),
                [project_id("ONE"), project_id("one")],
                ProfileFileFilter::ProfileProjects,
            ),
            Err(ProfileError::DuplicateProject(project_id)) if project_id.as_ref() == "ONE"
        ));
    }

    #[test]
    fn aggregate_rejects_duplicate_profile_names() {
        let profile = Profile::try_new(
            profile_name("work"),
            [project_id("ONE")],
            ProfileFileFilter::ProfileProjects,
        )
        .unwrap();

        assert!(matches!(
            Profiles::try_new(None, vec![profile.clone(), profile]),
            Err(ProfilesError::DuplicateProfile(name)) if name.as_str() == "work"
        ));
    }

    #[test]
    fn aggregate_requires_an_active_profile_to_exist() {
        assert!(matches!(
            Profiles::try_new(Some(profile_name("work")), Vec::new()),
            Err(ProfilesError::ActiveProfileNotFound(name)) if name.as_str() == "work"
        ));
    }

    #[test]
    fn aggregate_allows_empty_default_profiles() {
        assert_eq!(
            Profiles::default(),
            Profiles::try_new(None, Vec::new()).unwrap()
        );
    }
}
