use std::{
    fmt::{self, Display, Formatter},
    path::{Path, PathBuf},
};

use nutype::nutype;
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Names a managed project.
#[nutype(
    sanitize(trim),
    validate(predicate = is_project_name),
    derive(
        Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, AsRef, Display, Serialize, Deserialize,
    ),
    derive_unchecked(utoipa::ToSchema),
)]
pub struct ProjectName(String);

/// Identifies a managed project.
#[nutype(
    sanitize(trim, uppercase),
    validate(predicate = is_project_id),
    derive(
        Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, AsRef, Display, FromStr, Serialize,
        Deserialize,
    ),
    derive_unchecked(utoipa::ToSchema),
)]
pub struct ProjectId(String);

/// Identifies a managed project's canonical multiplexer session.
#[nutype(
    validate(predicate = is_project_mux_session_name),
    derive(
        Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, AsRef, Display, Serialize, Deserialize,
    ),
    derive_unchecked(utoipa::ToSchema),
)]
pub struct ProjectMuxSessionName(String);

/// Identifies an absolute managed-project filesystem path.
#[derive(Clone, Debug, Deserialize, Eq, Hash, PartialEq, Serialize, utoipa::ToSchema)]
#[serde(try_from = "PathBuf", into = "PathBuf")]
#[schema(value_type = String)]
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
#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize, utoipa::ToSchema)]
#[serde(try_from = "String", into = "String")]
#[schema(value_type = String)]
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
    title: ProjectName,
    mux_session_name: ProjectMuxSessionName,
    path: ProjectPath,
    color: ProjectColor,
}

impl Project {
    #[must_use]
    pub fn new(
        id: ProjectId,
        title: ProjectName,
        mux_session_name: ProjectMuxSessionName,
        path: ProjectPath,
        color: ProjectColor,
    ) -> Self {
        Self {
            id,
            title,
            mux_session_name,
            path,
            color,
        }
    }

    #[must_use]
    pub fn id(&self) -> &ProjectId {
        &self.id
    }

    #[must_use]
    pub fn title(&self) -> &ProjectName {
        &self.title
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
    pub const fn color(&self) -> ProjectColor {
        self.color
    }
}

#[derive(Debug, Error)]
#[error("project path must be absolute: {}", path.display())]
pub struct ProjectPathError {
    path: PathBuf,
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
        Project, ProjectColor, ProjectId, ProjectMuxSessionName, ProjectName, ProjectPath,
    };

    #[test]
    fn constructs_a_project_from_validated_identity_and_metadata() {
        let project = Project::new(
            ProjectId::try_new(" mux ").unwrap(),
            ProjectName::try_new(" mimux ").unwrap(),
            ProjectMuxSessionName::try_new("mimux-work").unwrap(),
            ProjectPath::try_new("/home/user/projects/mimux").unwrap(),
            ProjectColor::try_new("#EF5E54").unwrap(),
        );

        assert_eq!(project.id().as_ref(), "MUX");
        assert_eq!(project.title().as_ref(), "mimux");
        assert_eq!(project.mux_session_name().as_ref(), "mimux-work");
        assert_eq!(
            project.path().as_path(),
            PathBuf::from("/home/user/projects/mimux")
        );
        assert_eq!(project.color().to_string(), "#ef5e54");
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
}
