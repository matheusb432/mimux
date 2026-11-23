use std::{
    fmt,
    path::{Component, Path, PathBuf},
};

use thiserror::Error;

/// A file inside a checkout, relative to its root, without `..`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ArtifactPath(PathBuf);

#[derive(Clone, Debug, Error, Eq, PartialEq)]
pub enum ArtifactPathError {
    #[error("`{0}` is not a path inside the checkout")]
    Outside(String),
    #[error("`{0}` names no file")]
    Empty(String),
}

impl ArtifactPath {
    pub fn try_new(value: &str) -> Result<Self, ArtifactPathError> {
        let mut path = PathBuf::new();
        for component in Path::new(value).components() {
            match component {
                Component::Normal(name) => path.push(name),
                Component::CurDir => {}
                Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                    return Err(ArtifactPathError::Outside(value.to_owned()));
                }
            }
        }
        if path.as_os_str().is_empty() {
            return Err(ArtifactPathError::Empty(value.to_owned()));
        }
        Ok(Self(path))
    }

    #[must_use]
    pub fn as_path(&self) -> &Path {
        &self.0
    }
}

impl fmt::Display for ArtifactPath {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.display().fmt(formatter)
    }
}

/// The program and arguments another box runs in its checkout to install the delivered commit.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct InstallCommand(Vec<String>);

#[derive(Clone, Copy, Debug, Error, Eq, PartialEq)]
#[error("the install command names no program")]
pub struct InstallCommandError;

impl InstallCommand {
    pub fn try_new(words: Vec<String>) -> Result<Self, InstallCommandError> {
        if words.first().is_none_or(String::is_empty) {
            return Err(InstallCommandError);
        }
        Ok(Self(words))
    }

    #[must_use]
    pub fn words(&self) -> &[String] {
        &self.0
    }
}

/// `just update`.
impl Default for InstallCommand {
    fn default() -> Self {
        Self(vec!["just".to_owned(), "update".to_owned()])
    }
}

impl fmt::Display for InstallCommand {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0.join(" "))
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::{ArtifactPath, InstallCommand};

    #[test]
    fn artifact_paths_stay_inside_the_checkout() {
        assert_eq!(
            ArtifactPath::try_new("./target//release/acme")
                .unwrap()
                .as_path(),
            Path::new("target/release/acme")
        );
        for outside in ["", ".", "../acme", "target/../../acme", "/usr/bin/acme"] {
            assert!(ArtifactPath::try_new(outside).is_err(), "{outside}");
        }
    }

    #[test]
    fn an_install_command_names_a_program() {
        assert_eq!(InstallCommand::default().to_string(), "just update");
        assert!(InstallCommand::try_new(Vec::new()).is_err());
        assert!(InstallCommand::try_new(vec![String::new()]).is_err());
        assert_eq!(
            InstallCommand::try_new(vec![
                "just".to_owned(),
                "update".to_owned(),
                "--fast".to_owned()
            ])
            .unwrap()
            .to_string(),
            "just update --fast"
        );
    }
}
