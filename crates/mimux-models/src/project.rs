use std::{
    fmt::{self, Display, Formatter},
    path::{Path, PathBuf},
};

use nutype::nutype;
use thiserror::Error;

use crate::profiles::{ProjectAppearance, ProjectIcon};

/// Names a managed project.
#[nutype(
    sanitize(trim),
    validate(predicate = is_project_name),
    derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, AsRef, Display),
)]
pub struct ProjectName(String);

/// Identifies a managed project.
#[nutype(
    sanitize(trim, uppercase),
    validate(predicate = is_project_id),
    derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, AsRef, Display, FromStr),
)]
pub struct ProjectId(String);

/// Identifies a managed project's canonical multiplexer session.
#[nutype(
    validate(predicate = is_project_mux_session_name),
    derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, AsRef, Display),
)]
pub struct ProjectMuxSessionName(String);

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum ProjectStatus {
    Enabled,
    Disabled,
}

impl ProjectStatus {
    #[must_use]
    pub const fn is_enabled(self) -> bool {
        matches!(self, Self::Enabled)
    }
}

/// Maximum number of multiplexer sessions represented by one managed project tab.
pub const PROJECT_TMUX_SESSIONS_MAX: usize = 3;

/// Identifies an absolute managed-project filesystem path.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct ProjectPath(PathBuf);

impl ProjectPath {
    pub fn try_new(path: impl Into<PathBuf>) -> Result<Self, ProjectPathError> {
        let path = path.into();
        let is_linux_absolute = path.as_os_str().as_encoded_bytes().starts_with(b"/");
        if !path.is_absolute() && !is_linux_absolute {
            return Err(ProjectPathError { path });
        }

        Ok(Self(path))
    }

    #[must_use]
    pub fn as_path(&self) -> &Path {
        &self.0
    }
}

impl AsRef<Path> for ProjectPath {
    fn as_ref(&self) -> &Path {
        self.as_path()
    }
}

impl Display for ProjectPath {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}", self.0.display())
    }
}

impl TryFrom<PathBuf> for ProjectPath {
    type Error = ProjectPathError;

    fn try_from(path: PathBuf) -> Result<Self, Self::Error> {
        Self::try_new(path)
    }
}

impl From<ProjectPath> for PathBuf {
    fn from(path: ProjectPath) -> Self {
        path.0
    }
}

/// Stores an RGB project appearance color.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct ProjectColor([u8; 3]);

impl ProjectColor {
    #[must_use]
    pub const fn from_rgb(red: u8, green: u8, blue: u8) -> Self {
        Self([red, green, blue])
    }

    pub fn try_new(value: impl Into<String>) -> Result<Self, ProjectColorError> {
        let value = value.into();
        let normalized = value.trim();
        let [
            b'#',
            red_high,
            red_low,
            green_high,
            green_low,
            blue_high,
            blue_low,
        ] = normalized.as_bytes()
        else {
            return Err(ProjectColorError { value });
        };
        let Some(red) = rgb_component(*red_high, *red_low) else {
            return Err(ProjectColorError { value });
        };
        let Some(green) = rgb_component(*green_high, *green_low) else {
            return Err(ProjectColorError { value });
        };
        let Some(blue) = rgb_component(*blue_high, *blue_low) else {
            return Err(ProjectColorError { value });
        };

        Ok(Self::from_rgb(red, green, blue))
    }

    #[must_use]
    pub fn resolve(override_color: Option<Self>, project_color: Option<Self>) -> Self {
        override_color.or(project_color).unwrap_or_default()
    }
}

impl Default for ProjectColor {
    fn default() -> Self {
        Self::from_rgb(0xf4, 0x77, 0x00)
    }
}

impl Display for ProjectColor {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "#{:02x}{:02x}{:02x}",
            self.0[0], self.0[1], self.0[2]
        )
    }
}

impl TryFrom<String> for ProjectColor {
    type Error = ProjectColorError;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::try_new(value)
    }
}

impl From<ProjectColor> for String {
    fn from(value: ProjectColor) -> Self {
        value.to_string()
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Project {
    id: ProjectId,
    display_name: ProjectName,
    mux_session_name: ProjectMuxSessionName,
    path: ProjectPath,
    configured_color: Option<ProjectColor>,
    appearance: ProjectAppearance,
    status: ProjectStatus,
}

/// The ordered multiplexer sessions selectable within one managed project tab.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct ProjectMuxSessions {
    project_id: ProjectId,
    canonical_session_name: ProjectMuxSessionName,
    session_names: Vec<crate::SessionName>,
}

impl ProjectMuxSessions {
    pub fn try_new(
        project_id: ProjectId,
        canonical_session_name: ProjectMuxSessionName,
        session_names: impl IntoIterator<Item = crate::SessionName>,
    ) -> Result<Self, ProjectMuxSessionsError> {
        let session_names = session_names.into_iter().collect::<Vec<_>>();
        let canonical_name = crate::SessionName::from(canonical_session_name.clone());
        if !session_names.contains(&canonical_name) {
            return Err(ProjectMuxSessionsError::MissingCanonical {
                session_name: canonical_name,
            });
        }
        for (index, session_name) in session_names.iter().enumerate() {
            if session_names[..index].contains(session_name) {
                return Err(ProjectMuxSessionsError::Duplicate {
                    session_name: session_name.clone(),
                });
            }
        }

        let supported_session_names = Self::supported_session_names(&canonical_session_name);
        if let Some(session_name) = session_names
            .iter()
            .find(|session_name| !supported_session_names.contains(session_name))
        {
            return Err(ProjectMuxSessionsError::OutsideProject {
                session_name: session_name.clone(),
            });
        }
        let session_names = supported_session_names
            .into_iter()
            .filter(|session_name| session_names.contains(session_name))
            .collect();

        Ok(Self {
            project_id,
            canonical_session_name,
            session_names,
        })
    }

    #[must_use]
    pub fn project_id(&self) -> &ProjectId {
        &self.project_id
    }

    #[must_use]
    pub fn canonical_session_name(&self) -> &ProjectMuxSessionName {
        &self.canonical_session_name
    }

    #[must_use]
    pub fn session_names(&self) -> &[crate::SessionName] {
        &self.session_names
    }

    #[must_use]
    pub fn creation_session_names(&self) -> [crate::SessionName; 2] {
        let [_, first, second] = Self::supported_session_names(&self.canonical_session_name);
        [first, second]
    }

    #[must_use]
    pub fn contains(&self, session_name: &crate::SessionName) -> bool {
        self.session_names.contains(session_name)
    }

    #[must_use]
    pub fn supported_session_names(
        canonical_session_name: &ProjectMuxSessionName,
    ) -> [crate::SessionName; PROJECT_TMUX_SESSIONS_MAX] {
        let canonical = crate::SessionName::from(canonical_session_name.clone());
        let first = crate::SessionName::from_project_suffix(canonical_session_name, 1);
        let second = crate::SessionName::from_project_suffix(canonical_session_name, 2);
        [canonical, first, second]
    }
}

impl Project {
    #[must_use]
    pub fn new(
        id: ProjectId,
        display_name: ProjectName,
        mux_session_name: ProjectMuxSessionName,
        path: ProjectPath,
        configured_color: Option<ProjectColor>,
        status: ProjectStatus,
    ) -> Self {
        let inherited_color = configured_color.unwrap_or_default();
        Self::new_with_appearance(
            id,
            display_name,
            mux_session_name,
            path,
            configured_color,
            ProjectAppearance::with_inherited_color(ProjectIcon::default(), inherited_color),
            status,
        )
    }

    #[must_use]
    pub fn new_with_appearance(
        id: ProjectId,
        display_name: ProjectName,
        mux_session_name: ProjectMuxSessionName,
        path: ProjectPath,
        configured_color: Option<ProjectColor>,
        appearance: ProjectAppearance,
        status: ProjectStatus,
    ) -> Self {
        let appearance = if appearance.color_override().is_some() {
            appearance
        } else {
            ProjectAppearance::with_inherited_color(
                appearance.icon().clone(),
                configured_color.unwrap_or_default(),
            )
        };
        Self {
            id,
            display_name,
            mux_session_name,
            path,
            configured_color,
            appearance,
            status,
        }
    }

    #[must_use]
    pub fn id(&self) -> &ProjectId {
        &self.id
    }

    #[must_use]
    pub fn display_name(&self) -> &ProjectName {
        &self.display_name
    }

    #[must_use]
    pub fn mux_session_name(&self) -> &ProjectMuxSessionName {
        &self.mux_session_name
    }

    #[must_use]
    pub fn path(&self) -> &ProjectPath {
        &self.path
    }

    #[must_use]
    pub const fn configured_color(&self) -> Option<ProjectColor> {
        self.configured_color
    }

    #[must_use]
    pub fn color(&self) -> ProjectColor {
        self.configured_color.unwrap_or_default()
    }

    #[must_use]
    pub const fn appearance(&self) -> &ProjectAppearance {
        &self.appearance
    }

    #[must_use]
    pub const fn status(&self) -> ProjectStatus {
        self.status
    }

    #[must_use]
    pub const fn is_enabled(&self) -> bool {
        self.status.is_enabled()
    }
}

#[derive(Debug, Error)]
#[error("project path must be absolute: {}", path.display())]
pub struct ProjectPathError {
    path: PathBuf,
}

#[derive(Clone, Debug, Error, Eq, PartialEq)]
pub enum ProjectMuxSessionsError {
    #[error("project multiplexer sessions omit the canonical session: {session_name}")]
    MissingCanonical { session_name: crate::SessionName },
    #[error("project multiplexer session is duplicated: {session_name}")]
    Duplicate { session_name: crate::SessionName },
    #[error("multiplexer session does not belong to the project: {session_name}")]
    OutsideProject { session_name: crate::SessionName },
}

#[derive(Debug, Error)]
#[error("project color must use #rrggbb RGB notation: {value}")]
pub struct ProjectColorError {
    value: String,
}

fn is_project_name(raw: &str) -> bool {
    !raw.is_empty() && !raw.eq_ignore_ascii_case("project")
}

fn is_project_id(raw: &str) -> bool {
    (2..=4).contains(&raw.len()) && raw.chars().all(|character| character.is_ascii_uppercase())
}

fn is_project_mux_session_name(value: &str) -> bool {
    (1..=64).contains(&value.len())
        && !value.starts_with("scratch-")
        && value
            .bytes()
            .next()
            .is_some_and(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit())
        && value.bytes().all(|byte| {
            byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'_' | b'-')
        })
}

fn rgb_component(high: u8, low: u8) -> Option<u8> {
    Some(hex_digit(high)? * 16 + hex_digit(low)?)
}

fn hex_digit(value: u8) -> Option<u8> {
    match value {
        b'0'..=b'9' => Some(value - b'0'),
        b'a'..=b'f' => Some(value - b'a' + 10),
        b'A'..=b'F' => Some(value - b'A' + 10),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::{
        Project, ProjectColor, ProjectId, ProjectMuxSessionName, ProjectMuxSessions,
        ProjectMuxSessionsError, ProjectName, ProjectPath, ProjectStatus,
    };

    fn session_name(value: &str) -> crate::SessionName {
        crate::SessionName::try_new(value).unwrap()
    }

    #[test]
    fn constructs_a_project_from_validated_identity_and_metadata() {
        let project = Project::new(
            ProjectId::try_new(" mux ").unwrap(),
            ProjectName::try_new(" mimux ").unwrap(),
            ProjectMuxSessionName::try_new("mimux-work").unwrap(),
            ProjectPath::try_new("/home/user/projects/mimux").unwrap(),
            Some(ProjectColor::try_new("#EF5E54").unwrap()),
            ProjectStatus::Enabled,
        );

        assert_eq!(project.id().as_ref(), "MUX");
        assert_eq!(project.display_name().as_ref(), "mimux");
        assert_eq!(project.mux_session_name().as_ref(), "mimux-work");
        assert_eq!(
            project.path().as_path(),
            PathBuf::from("/home/user/projects/mimux")
        );
        assert_eq!(project.color().to_string(), "#ef5e54");
        assert_eq!(
            project.configured_color(),
            Some(ProjectColor::try_new("#ef5e54").unwrap())
        );
        assert_eq!(project.appearance().icon().as_str(), "folder-git-2");
        assert_eq!(project.appearance().color().to_string(), "#ef5e54");
        assert_eq!(project.appearance().color_override(), None);
        assert_eq!(project.status(), ProjectStatus::Enabled);
    }

    #[test]
    fn rejects_relative_path() {
        assert!(ProjectPath::try_new("projects/mimux").is_err());
    }

    #[test]
    fn project_mux_session_name_enforces_the_loom_contract() {
        assert_eq!(
            ProjectMuxSessionName::try_new("mimux-work_2")
                .unwrap()
                .as_ref(),
            "mimux-work_2"
        );
        for invalid in ["", "Mimux", "-mimux", "mimux.work", "scratch-mimux"] {
            assert!(ProjectMuxSessionName::try_new(invalid).is_err());
        }
        assert!(ProjectMuxSessionName::try_new("m".repeat(65)).is_err());
    }

    #[test]
    fn project_name_preserves_the_shared_managed_project_contract() {
        assert_eq!(ProjectName::try_new(" loom ").unwrap().as_ref(), "loom");
        assert!(ProjectName::try_new("project").is_err());
    }

    #[test]
    fn project_color_accepts_any_rgb_and_normalizes_hex() {
        assert_eq!(
            ProjectColor::try_new(" #A0dD72 ").unwrap().to_string(),
            "#a0dd72"
        );
        assert!(ProjectColor::try_new("orange").is_err());
        assert!(ProjectColor::try_new("#abcd").is_err());
        assert!(ProjectColor::try_new("#gg0000").is_err());
    }

    #[test]
    fn project_color_resolves_override_then_project_then_mimux_default() {
        let override_color = ProjectColor::try_new("#123abc").unwrap();
        let project_color = ProjectColor::try_new("#ef5e54").unwrap();

        assert_eq!(
            ProjectColor::resolve(Some(override_color), Some(project_color)),
            override_color
        );
        assert_eq!(
            ProjectColor::resolve(None, Some(project_color)),
            project_color
        );
        assert_eq!(ProjectColor::resolve(None, None), ProjectColor::default());
        assert_eq!(ProjectColor::default().to_string(), "#f47700");
    }

    #[test]
    fn project_mux_sessions_normalize_the_three_supported_slots() {
        let sessions = ProjectMuxSessions::try_new(
            ProjectId::try_new("MUX").unwrap(),
            ProjectMuxSessionName::try_new("mux").unwrap(),
            [session_name("mux-2"), session_name("mux")],
        )
        .unwrap();

        assert_eq!(
            sessions.session_names(),
            [session_name("mux"), session_name("mux-2")]
        );
        assert_eq!(
            sessions.creation_session_names(),
            [session_name("mux-1"), session_name("mux-2")]
        );
    }

    #[test]
    fn project_mux_sessions_reject_missing_duplicate_and_foreign_names() {
        let project_id = ProjectId::try_new("MUX").unwrap();
        let canonical = ProjectMuxSessionName::try_new("mux").unwrap();

        assert_eq!(
            ProjectMuxSessions::try_new(
                project_id.clone(),
                canonical.clone(),
                [session_name("mux-1")],
            ),
            Err(ProjectMuxSessionsError::MissingCanonical {
                session_name: session_name("mux"),
            })
        );
        assert!(matches!(
            ProjectMuxSessions::try_new(
                project_id.clone(),
                canonical.clone(),
                [session_name("mux"), session_name("mux")],
            ),
            Err(ProjectMuxSessionsError::Duplicate { .. })
        ));
        assert!(matches!(
            ProjectMuxSessions::try_new(
                project_id,
                canonical,
                [session_name("mux"), session_name("mux-3")],
            ),
            Err(ProjectMuxSessionsError::OutsideProject { .. })
        ));
    }
}
