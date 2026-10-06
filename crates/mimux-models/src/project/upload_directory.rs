use std::path::{Path, PathBuf};

use super::ProjectPath;
use crate::host_path;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ProjectUploadDirectoryKind {
    Relative,
    Absolute,
}

impl ProjectUploadDirectoryKind {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Relative => "relative",
            Self::Absolute => "absolute",
        }
    }
}

impl TryFrom<&str> for ProjectUploadDirectoryKind {
    type Error = ProjectUploadDirectoryError;

    fn try_from(value: &str) -> Result<Self, Self::Error> {
        match value {
            "relative" => Ok(Self::Relative),
            "absolute" => Ok(Self::Absolute),
            _ => Err(ProjectUploadDirectoryError),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ProjectUploadDirectory(String);

impl ProjectUploadDirectory {
    pub fn try_new(
        kind: ProjectUploadDirectoryKind,
        path: String,
    ) -> Result<Self, ProjectUploadDirectoryError> {
        let is_valid_for_kind = match kind {
            ProjectUploadDirectoryKind::Absolute => host_path::is_absolute(&path),
            ProjectUploadDirectoryKind::Relative => !host_path::is_anchored(&path),
        };
        if path.is_empty()
            || path.len() > 4096
            || path.contains('\0')
            || path
                .split(['/', '\\'])
                .any(|part| matches!(part, "." | ".."))
            || !is_valid_for_kind
        {
            return Err(ProjectUploadDirectoryError);
        }
        Ok(Self(path))
    }

    #[must_use]
    pub fn kind(&self) -> ProjectUploadDirectoryKind {
        if host_path::is_absolute(&self.0) {
            ProjectUploadDirectoryKind::Absolute
        } else {
            ProjectUploadDirectoryKind::Relative
        }
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    #[must_use]
    pub fn resolve(&self, project: &ProjectPath) -> PathBuf {
        match self.kind() {
            ProjectUploadDirectoryKind::Relative => project.as_ref().join(&self.0),
            ProjectUploadDirectoryKind::Absolute => PathBuf::from(&self.0),
        }
    }

    #[must_use]
    pub fn uses_mimux_directory(&self, project: &ProjectPath) -> bool {
        self.resolve(project)
            .starts_with(project.as_ref().join(".mimux"))
    }

    #[must_use]
    pub fn relative_path(&self) -> Option<&Path> {
        (self.kind() == ProjectUploadDirectoryKind::Relative).then(|| Path::new(&self.0))
    }
}

impl Default for ProjectUploadDirectory {
    fn default() -> Self {
        Self(".mimux/uploaded".to_owned())
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, thiserror::Error)]
#[error("upload directory must match its path kind and cannot contain . or .. components")]
pub struct ProjectUploadDirectoryError;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn upload_destinations_enforce_kind_and_project_relative_paths() {
        for path in [
            "",
            "../uploads",
            "assets/../uploads",
            "./uploads",
            "/uploads",
            "..\\uploads",
            "C:uploads",
            "bad\0path",
        ] {
            assert!(
                ProjectUploadDirectory::try_new(
                    ProjectUploadDirectoryKind::Relative,
                    path.to_owned()
                )
                .is_err()
            );
        }
        assert!(
            ProjectUploadDirectory::try_new(
                ProjectUploadDirectoryKind::Absolute,
                "uploads".to_owned()
            )
            .is_err()
        );
        let first = ProjectPath::try_new("/srv/first".into()).unwrap();
        let second = ProjectPath::try_new("/srv/second".into()).unwrap();
        let relative = ProjectUploadDirectory::default();
        assert_eq!(
            relative.resolve(&first),
            Path::new("/srv/first/.mimux/uploaded")
        );
        assert_eq!(
            relative.resolve(&second),
            Path::new("/srv/second/.mimux/uploaded")
        );
        let absolute = ProjectUploadDirectory::try_new(
            ProjectUploadDirectoryKind::Absolute,
            "/srv/inbox".to_owned(),
        )
        .unwrap();
        assert_eq!(absolute.resolve(&first), absolute.resolve(&second));
        assert!(!absolute.uses_mimux_directory(&first));
    }
}
