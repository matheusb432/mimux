use std::path::{Path, PathBuf};

use thiserror::Error;

use crate::SessionName;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Project {
    path: PathBuf,
    session_name: SessionName,
}

impl Project {
    pub fn try_new(path: PathBuf, session_name: impl Into<String>) -> Result<Self, ProjectError> {
        let is_linux_absolute = path.as_os_str().as_encoded_bytes().starts_with(b"/");
        if !path.is_absolute() && !is_linux_absolute {
            return Err(ProjectError::PathMustBeAbsolute(path));
        }

        Ok(Self {
            path,
            session_name: SessionName::try_new(session_name.into())?,
        })
    }

    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    #[must_use]
    pub fn session_name(&self) -> &SessionName {
        &self.session_name
    }
}

#[derive(Debug, Error)]
pub enum ProjectError {
    #[error("project path must be absolute: {0}")]
    PathMustBeAbsolute(PathBuf),
    #[error(transparent)]
    SessionName(#[from] crate::SessionNameError),
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::Project;

    #[test]
    fn accepts_absolute_path_and_valid_terminal_identity() {
        let project = Project::try_new(PathBuf::from("/home/user/projects/mimux"), "mimux");

        assert!(project.is_ok());
    }

    #[test]
    fn rejects_relative_path() {
        let project = Project::try_new(PathBuf::from("projects/mimux"), "mimux");

        assert!(project.is_err());
    }

    #[test]
    fn rejects_invalid_terminal_identity() {
        let project = Project::try_new(PathBuf::from("/home/user/projects/mimux"), "");

        assert!(project.is_err());
    }

    #[test]
    fn accessors_expose_validated_path_and_terminal_identity() {
        let project = Project::try_new(PathBuf::from("/home/user/projects/mimux"), "mimux")
            .expect("valid project");

        assert_eq!(project.path(), PathBuf::from("/home/user/projects/mimux"));
        assert_eq!(project.session_name().as_ref(), "mimux");
    }
}
