use std::path::Path;

use thiserror::Error;

use super::ViewableFileExtensions;

/// Chooses which terminal-detected files a project exposes in quick read.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum ProjectQuickReadMode {
    #[default]
    All,
    Include,
    Exclude,
    Disabled,
}

impl ProjectQuickReadMode {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Include => "include",
            Self::Exclude => "exclude",
            Self::Disabled => "disabled",
        }
    }
}

impl TryFrom<&str> for ProjectQuickReadMode {
    type Error = ProjectQuickReadModeError;

    fn try_from(value: &str) -> Result<Self, Self::Error> {
        match value {
            "all" => Ok(Self::All),
            "include" => Ok(Self::Include),
            "exclude" => Ok(Self::Exclude),
            "disabled" => Ok(Self::Disabled),
            _ => Err(ProjectQuickReadModeError {
                value: value.to_owned(),
            }),
        }
    }
}

#[derive(Clone, Debug, Error, Eq, PartialEq)]
#[error("invalid project quick-read mode: {value}")]
pub struct ProjectQuickReadModeError {
    value: String,
}

/// A project-owned policy, independent of profile membership or file-browser filters.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ProjectQuickReadPolicy {
    mode: ProjectQuickReadMode,
    extensions: ViewableFileExtensions,
}

impl ProjectQuickReadPolicy {
    #[must_use]
    pub const fn new(mode: ProjectQuickReadMode, extensions: ViewableFileExtensions) -> Self {
        Self { mode, extensions }
    }

    #[must_use]
    pub const fn mode(&self) -> ProjectQuickReadMode {
        self.mode
    }

    #[must_use]
    pub const fn extensions(&self) -> &ViewableFileExtensions {
        &self.extensions
    }

    /// Whether the project offers folders its terminals show, which extensions cannot match.
    #[must_use]
    pub const fn allows_directories(&self) -> bool {
        !matches!(self.mode, ProjectQuickReadMode::Disabled)
    }

    #[must_use]
    pub fn allows(&self, path: &Path) -> bool {
        match self.mode {
            ProjectQuickReadMode::All => true,
            ProjectQuickReadMode::Disabled => false,
            ProjectQuickReadMode::Include => self.extensions.matches_path(path),
            ProjectQuickReadMode::Exclude => !self.extensions.matches_path(path),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modes_preserve_the_default_and_apply_normalized_suffixes() {
        let extensions =
            ViewableFileExtensions::try_new([".MD", "d.ts"].map(str::to_owned).to_vec()).unwrap();
        for (mode, expected) in [
            (ProjectQuickReadMode::All, [true, true, true, true, true]),
            (
                ProjectQuickReadMode::Include,
                [true, true, false, false, false],
            ),
            (
                ProjectQuickReadMode::Exclude,
                [false, false, true, true, true],
            ),
            (ProjectQuickReadMode::Disabled, [false; 5]),
        ] {
            let policy = ProjectQuickReadPolicy::new(mode, extensions.clone());
            for (path, allowed) in [
                "note.MD",
                "types.D.TS",
                "cmd.ts",
                "readme",
                "notes.md/file.txt",
            ]
            .into_iter()
            .zip(expected)
            {
                assert_eq!(policy.allows(Path::new(path)), allowed, "{mode:?}: {path}");
            }
        }
        assert!(ProjectQuickReadPolicy::default().allows(Path::new("any.log")));
    }

    #[test]
    fn empty_selection_includes_nothing_and_excludes_nothing() {
        let empty = ViewableFileExtensions::try_new(Vec::<String>::new()).unwrap();
        assert!(
            !ProjectQuickReadPolicy::new(ProjectQuickReadMode::Include, empty.clone())
                .allows(Path::new("note.md"))
        );
        assert!(
            ProjectQuickReadPolicy::new(ProjectQuickReadMode::Exclude, empty)
                .allows(Path::new("note.md"))
        );
    }
}
