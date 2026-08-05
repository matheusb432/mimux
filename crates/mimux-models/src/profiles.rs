use thiserror::Error;

use crate::{SessionName, SessionNameError};

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub enum ProjectIcon {
    #[default]
    FolderGit2,
    GitBranch,
    Code2,
    Braces,
    FileCode2,
    Box,
    Package,
    Container,
    Database,
    Server,
    Cloud,
    Globe2,
    Cpu,
    Terminal,
    Bug,
    Flask,
    Rocket,
    Wrench,
    Settings2,
    Layers3,
    Workflow,
    Cable,
    AppWindow,
    Chart,
    Custom(String),
}

impl ProjectIcon {
    pub const ALL: [Self; 24] = [
        Self::FolderGit2,
        Self::GitBranch,
        Self::Code2,
        Self::Braces,
        Self::FileCode2,
        Self::Box,
        Self::Package,
        Self::Container,
        Self::Database,
        Self::Server,
        Self::Cloud,
        Self::Globe2,
        Self::Cpu,
        Self::Terminal,
        Self::Bug,
        Self::Flask,
        Self::Rocket,
        Self::Wrench,
        Self::Settings2,
        Self::Layers3,
        Self::Workflow,
        Self::Cable,
        Self::AppWindow,
        Self::Chart,
    ];

    #[must_use]
    pub fn as_str(&self) -> &str {
        match self {
            Self::FolderGit2 => "folder-git-2",
            Self::GitBranch => "git-branch",
            Self::Code2 => "code-2",
            Self::Braces => "braces",
            Self::FileCode2 => "file-code-2",
            Self::Box => "box",
            Self::Package => "package",
            Self::Container => "container",
            Self::Database => "database",
            Self::Server => "server",
            Self::Cloud => "cloud",
            Self::Globe2 => "globe-2",
            Self::Cpu => "cpu",
            Self::Terminal => "terminal",
            Self::Bug => "bug",
            Self::Flask => "flask",
            Self::Rocket => "rocket",
            Self::Wrench => "wrench",
            Self::Settings2 => "settings-2",
            Self::Layers3 => "layers-3",
            Self::Workflow => "workflow",
            Self::Cable => "cable",
            Self::AppWindow => "app-window",
            Self::Chart => "chart",
            Self::Custom(value) => value,
        }
    }

    pub fn try_new(value: impl Into<String>) -> Result<Self, ProjectAppearanceError> {
        let value = value.into();
        match value.as_str() {
            "folder-git-2" => Ok(Self::FolderGit2),
            "git-branch" => Ok(Self::GitBranch),
            "code-2" => Ok(Self::Code2),
            "braces" => Ok(Self::Braces),
            "file-code-2" => Ok(Self::FileCode2),
            "box" => Ok(Self::Box),
            "package" => Ok(Self::Package),
            "container" => Ok(Self::Container),
            "database" => Ok(Self::Database),
            "server" => Ok(Self::Server),
            "cloud" => Ok(Self::Cloud),
            "globe-2" => Ok(Self::Globe2),
            "cpu" => Ok(Self::Cpu),
            "terminal" => Ok(Self::Terminal),
            "bug" => Ok(Self::Bug),
            "flask" => Ok(Self::Flask),
            "rocket" => Ok(Self::Rocket),
            "wrench" => Ok(Self::Wrench),
            "settings-2" => Ok(Self::Settings2),
            "layers-3" => Ok(Self::Layers3),
            "workflow" => Ok(Self::Workflow),
            "cable" => Ok(Self::Cable),
            "app-window" => Ok(Self::AppWindow),
            "chart" => Ok(Self::Chart),
            _ if is_lucide_icon_id(&value) => Ok(Self::Custom(value)),
            _ => Err(ProjectAppearanceError::UnknownIcon { value }),
        }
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

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum ProjectColor {
    #[default]
    Orange,
    Pink,
    Red,
    Amber,
    Lime,
    Green,
    Teal,
    Cyan,
    Blue,
    Violet,
}

impl ProjectColor {
    pub const ALL: [Self; 10] = [
        Self::Orange,
        Self::Pink,
        Self::Red,
        Self::Amber,
        Self::Lime,
        Self::Green,
        Self::Teal,
        Self::Cyan,
        Self::Blue,
        Self::Violet,
    ];

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Orange => "orange",
            Self::Pink => "pink",
            Self::Red => "red",
            Self::Amber => "amber",
            Self::Lime => "lime",
            Self::Green => "green",
            Self::Teal => "teal",
            Self::Cyan => "cyan",
            Self::Blue => "blue",
            Self::Violet => "violet",
        }
    }

    pub fn try_new(value: impl Into<String>) -> Result<Self, ProjectAppearanceError> {
        let value = value.into();
        match value.as_str() {
            "orange" => Ok(Self::Orange),
            "pink" => Ok(Self::Pink),
            "red" => Ok(Self::Red),
            "amber" => Ok(Self::Amber),
            "lime" => Ok(Self::Lime),
            "green" => Ok(Self::Green),
            "teal" => Ok(Self::Teal),
            "cyan" => Ok(Self::Cyan),
            "blue" => Ok(Self::Blue),
            "violet" => Ok(Self::Violet),
            _ => Err(ProjectAppearanceError::UnknownColor { value }),
        }
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ProjectAppearance {
    icon: ProjectIcon,
    color: ProjectColor,
}

impl ProjectAppearance {
    #[must_use]
    pub fn new(icon: ProjectIcon, color: ProjectColor) -> Self {
        Self { icon, color }
    }

    pub fn try_new(
        icon: impl Into<String>,
        color: impl Into<String>,
    ) -> Result<Self, ProjectAppearanceError> {
        Ok(Self {
            icon: ProjectIcon::try_new(icon)?,
            color: ProjectColor::try_new(color)?,
        })
    }

    #[must_use]
    pub fn icon(&self) -> ProjectIcon {
        self.icon.clone()
    }

    #[must_use]
    pub const fn color(&self) -> ProjectColor {
        self.color
    }

    #[must_use]
    pub fn into_parts(self) -> (ProjectIcon, ProjectColor) {
        (self.icon, self.color)
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ProfileName(String);

impl ProfileName {
    pub fn try_new(value: impl Into<String>) -> Result<Self, ProfileError> {
        let value = value.into().trim().to_string();
        if value.is_empty() {
            return Err(ProfileError::BlankName);
        }

        Ok(Self(value))
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Profile {
    name: ProfileName,
    projects: Vec<SessionName>,
    project_appearances: Vec<ProjectAppearance>,
    all_files_enabled: bool,
}

impl Profile {
    pub fn try_new(
        name: impl Into<String>,
        projects: impl IntoIterator<Item = String>,
        all_files_enabled: bool,
    ) -> Result<Self, ProfileError> {
        Self::try_new_with_appearances(
            name,
            projects
                .into_iter()
                .map(|project_session_name| (project_session_name, ProjectAppearance::default())),
            all_files_enabled,
        )
    }

    pub fn try_new_with_appearances(
        name: impl Into<String>,
        projects: impl IntoIterator<Item = (String, ProjectAppearance)>,
        all_files_enabled: bool,
    ) -> Result<Self, ProfileError> {
        let name = ProfileName::try_new(name)?;
        let (projects, project_appearances) = projects
            .into_iter()
            .map(|(value, appearance)| {
                SessionName::try_new(value.clone())
                    .map(|project_session_name| (project_session_name, appearance))
                    .map_err(|source| ProfileError::InvalidProjectSessionName { value, source })
            })
            .collect::<Result<Vec<_>, _>>()?
            .into_iter()
            .unzip::<_, _, Vec<_>, Vec<_>>();

        if let Some(project_session_name) =
            projects
                .iter()
                .enumerate()
                .find_map(|(index, project_session_name)| {
                    projects[..index]
                        .contains(project_session_name)
                        .then(|| project_session_name.as_ref().to_string())
                })
        {
            return Err(ProfileError::DuplicateProject {
                project_session_name,
            });
        }

        Ok(Self {
            name,
            projects,
            project_appearances,
            all_files_enabled,
        })
    }

    #[must_use]
    pub fn name(&self) -> &ProfileName {
        &self.name
    }

    #[must_use]
    pub fn projects(&self) -> &[SessionName] {
        &self.projects
    }

    /// Iterates over each project together with its validated appearance.
    pub fn projects_with_appearances(
        &self,
    ) -> impl ExactSizeIterator<Item = (&SessionName, &ProjectAppearance)> {
        self.projects.iter().zip(&self.project_appearances)
    }

    #[must_use]
    pub fn project_appearance(
        &self,
        project_session_name: &SessionName,
    ) -> Option<ProjectAppearance> {
        self.projects
            .iter()
            .position(|candidate| candidate == project_session_name)
            .map(|index| self.project_appearances[index].clone())
    }

    #[must_use]
    pub fn all_files_enabled(&self) -> bool {
        self.all_files_enabled
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Profiles {
    active_profile_name: Option<ProfileName>,
    profiles: Vec<Profile>,
}

impl Profiles {
    pub fn try_new(
        active_profile_name: Option<String>,
        profiles: Vec<Profile>,
    ) -> Result<Self, ProfilesError> {
        if let Some(profile_name) = profiles.iter().enumerate().find_map(|(index, profile)| {
            profiles[..index]
                .iter()
                .any(|other| other.name == profile.name)
                .then(|| profile.name.as_str().to_string())
        }) {
            return Err(ProfilesError::DuplicateProfile { profile_name });
        }

        let active_profile_name = active_profile_name
            .map(|value| {
                let profile_name = value.trim().to_string();
                ProfileName::try_new(value)
                    .map_err(|_| ProfilesError::ActiveProfileNotFound { profile_name })
            })
            .transpose()?;
        if let Some(active_profile_name) = &active_profile_name
            && !profiles
                .iter()
                .any(|profile| profile.name == *active_profile_name)
        {
            return Err(ProfilesError::ActiveProfileNotFound {
                profile_name: active_profile_name.as_str().to_string(),
            });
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
            .and_then(|active_profile_name| self.profile(active_profile_name.as_str()))
    }

    #[must_use]
    pub fn profiles(&self) -> &[Profile] {
        &self.profiles
    }

    #[must_use]
    pub fn profile(&self, profile_name: &str) -> Option<&Profile> {
        self.profiles
            .iter()
            .find(|profile| profile.name.as_str() == profile_name)
    }
}

#[derive(Debug, Error)]
pub enum ProfileError {
    #[error("profile name cannot be blank")]
    BlankName,
    #[error("duplicate project in profile: {project_session_name}")]
    DuplicateProject { project_session_name: String },
    #[error("invalid project session name: {value}")]
    InvalidProjectSessionName {
        value: String,
        #[source]
        source: SessionNameError,
    },
}

#[derive(Debug, Error)]
pub enum ProjectAppearanceError {
    #[error("unknown project icon: {value}")]
    UnknownIcon { value: String },
    #[error("unknown project color: {value}")]
    UnknownColor { value: String },
}

#[derive(Debug, Error)]
pub enum ProfilesError {
    #[error("duplicate profile: {profile_name}")]
    DuplicateProfile { profile_name: String },
    #[error("active profile does not exist: {profile_name}")]
    ActiveProfileNotFound { profile_name: String },
}

#[cfg(test)]
mod tests {
    use super::{
        Profile, ProfileError, ProfileName, Profiles, ProfilesError, ProjectAppearance,
        ProjectAppearanceError, ProjectColor, ProjectIcon,
    };

    #[test]
    fn profile_name_trims_and_rejects_blank_values() {
        assert_eq!(ProfileName::try_new(" work ").unwrap().as_str(), "work");
        assert!(matches!(
            ProfileName::try_new(" \t "),
            Err(ProfileError::BlankName)
        ));
    }

    #[test]
    fn profile_accepts_unique_ordered_projects() {
        let profile = Profile::try_new("work", ["one".into(), "two".into()], false).unwrap();

        assert_eq!(profile.name().as_str(), "work");
        assert_eq!(
            profile
                .projects()
                .iter()
                .map(AsRef::as_ref)
                .collect::<Vec<_>>(),
            ["one", "two"]
        );
        assert_eq!(
            profile.project_appearance(&profile.projects()[0]),
            Some(ProjectAppearance::default())
        );
    }

    #[test]
    fn project_appearance_accepts_lucide_ids_and_colors() {
        assert_eq!(
            ProjectIcon::ALL
                .into_iter()
                .map(|icon| icon.as_str().to_owned())
                .collect::<Vec<_>>(),
            [
                "folder-git-2",
                "git-branch",
                "code-2",
                "braces",
                "file-code-2",
                "box",
                "package",
                "container",
                "database",
                "server",
                "cloud",
                "globe-2",
                "cpu",
                "terminal",
                "bug",
                "flask",
                "rocket",
                "wrench",
                "settings-2",
                "layers-3",
                "workflow",
                "cable",
                "app-window",
                "chart",
            ]
        );
        assert_eq!(
            ProjectColor::ALL
                .into_iter()
                .map(ProjectColor::as_str)
                .collect::<Vec<_>>(),
            [
                "orange", "pink", "red", "amber", "lime", "green", "teal", "cyan", "blue",
                "violet",
            ]
        );
        assert!(matches!(
            ProjectAppearance::try_new("heart", "orange"),
            Ok(ProjectAppearance { .. })
        ));
        assert!(matches!(
            ProjectAppearance::try_new("not a lucide icon", "orange"),
            Err(ProjectAppearanceError::UnknownIcon { value }) if value == "not a lucide icon"
        ));
        assert!(matches!(
            ProjectAppearance::try_new("folder-git-2", "beige"),
            Err(ProjectAppearanceError::UnknownColor { value }) if value == "beige"
        ));
    }

    #[test]
    fn profile_preserves_project_specific_appearance() {
        let appearance = ProjectAppearance::try_new("database", "teal").unwrap();
        let profile =
            Profile::try_new_with_appearances("work", [("one".into(), appearance.clone())], false)
                .unwrap();

        assert_eq!(
            profile.project_appearance(&profile.projects()[0]),
            Some(appearance)
        );
    }

    #[test]
    fn profile_preserves_file_access_setting() {
        let disabled = Profile::try_new("work", Vec::new(), false).unwrap();
        let enabled = Profile::try_new("personal", Vec::new(), true).unwrap();

        assert!(!disabled.all_files_enabled());
        assert!(enabled.all_files_enabled());
    }

    #[test]
    fn profile_rejects_duplicate_normalized_projects() {
        assert!(matches!(
            Profile::try_new("work", ["one".into(), " one ".into()], false),
            Err(ProfileError::DuplicateProject {
                project_session_name,
            }) if project_session_name == "one"
        ));
    }

    #[test]
    fn aggregate_rejects_duplicate_profile_names() {
        let profile = Profile::try_new("work", ["one".into()], false).unwrap();

        assert!(matches!(
            Profiles::try_new(None, vec![profile.clone(), profile]),
            Err(ProfilesError::DuplicateProfile { profile_name }) if profile_name == "work"
        ));
    }

    #[test]
    fn aggregate_requires_an_active_profile_to_exist() {
        assert!(matches!(
            Profiles::try_new(Some("work".into()), Vec::new()),
            Err(ProfilesError::ActiveProfileNotFound { profile_name }) if profile_name == "work"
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
