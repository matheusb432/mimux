//! Which catalogue projects `project clone` and `project export` act on, what cloning does to
//! each, and the names of the archives an export writes.

use std::path::{Component, Path, PathBuf};

use thiserror::Error;

use super::{Project, ProjectId, catalogue::ProjectGitRemote};

/// The directory under the home directory that exports write to unless given an output path.
pub const PROJECT_EXPORT_DIRECTORY_NAME: &str = "mimux-exports";

/// The projects a clone selects: one by its ID, or every managed project.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ProjectCheckoutSelection {
    One(ProjectId),
    All,
}

#[derive(Clone, Debug, Error, Eq, PartialEq)]
pub enum ProjectCheckoutSelectionError {
    #[error("project not found: {0}")]
    NotFound(ProjectId),
    #[error("project {0} is unmanaged; bring it back with `mimux project manage {0}`")]
    Unmanaged(ProjectId),
}

/// The managed projects, paused ones included, that a clone selects.
pub fn select_clone_projects<'project>(
    projects: &'project [Project],
    selection: &ProjectCheckoutSelection,
) -> Result<Vec<&'project Project>, ProjectCheckoutSelectionError> {
    match selection {
        ProjectCheckoutSelection::One(project_id) => {
            select_managed_project(projects, project_id).map(|project| vec![project])
        }
        ProjectCheckoutSelection::All => Ok(projects
            .iter()
            .filter(|project| project.status().is_managed())
            .collect()),
    }
}

/// The managed project with `project_id`, which a single export or clone accepts.
pub fn select_managed_project<'project>(
    projects: &'project [Project],
    project_id: &ProjectId,
) -> Result<&'project Project, ProjectCheckoutSelectionError> {
    let project = projects
        .iter()
        .find(|project| project.id() == project_id)
        .ok_or_else(|| ProjectCheckoutSelectionError::NotFound(project_id.clone()))?;
    if project.status().is_managed() {
        Ok(project)
    } else {
        Err(ProjectCheckoutSelectionError::Unmanaged(project_id.clone()))
    }
}

/// The managed project whose directory holds `path`, the innermost when projects nest.
#[must_use]
pub fn find_managed_project_containing<'project>(
    projects: &'project [Project],
    path: &Path,
) -> Option<&'project Project> {
    projects
        .iter()
        .filter(|project| project.status().is_managed() && path.starts_with(project.path()))
        .max_by_key(|project| project.path().as_path().components().count())
}

/// The managed project of `directory`: the one containing it, or else the one containing its
/// counterpart in a checkout when it lies in a worktree `<checkout>.<name>` beside that checkout.
/// Each `.` in a component splits it, the innermost component and the longest checkout name first.
#[must_use]
pub fn find_managed_project_for_directory<'project>(
    projects: &'project [Project],
    directory: &Path,
) -> Option<&'project Project> {
    if let Some(project) = find_managed_project_containing(projects, directory) {
        return Some(project);
    }
    let components = directory.components().collect::<Vec<_>>();
    (0..components.len()).rev().find_map(|index| {
        let name = components[index].as_os_str().to_str()?;
        name.rmatch_indices('.')
            .map(|(dot_index, _)| &name[..dot_index])
            .filter(|checkout_name| !checkout_name.is_empty())
            .find_map(|checkout_name| {
                let mut checkout_root = components[..index].iter().collect::<PathBuf>();
                checkout_root.push(checkout_name);
                let mut checkout_directory = checkout_root.clone();
                checkout_directory.extend(&components[index + 1..]);
                find_managed_project_containing(projects, &checkout_directory)
                    .filter(|project| project.path().as_path().starts_with(&checkout_root))
            })
    })
}

/// The projects a full export archives: active ones that include themselves in it.
#[must_use]
pub fn select_full_export_projects(projects: &[Project]) -> Vec<&Project> {
    projects
        .iter()
        .filter(|project| project.is_active() && project.include_in_full_export())
        .collect()
}

/// What a clone does for one selected project.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ProjectCloneStep<'project> {
    /// The project names no remote to clone from.
    NoRemote,
    /// Something already exists at the project's directory, which the clone leaves alone.
    Present,
    Clone(&'project ProjectGitRemote),
}

impl<'project> ProjectCloneStep<'project> {
    #[must_use]
    pub fn new(project: &'project Project, directory_exists: bool) -> Self {
        match project.git_remote() {
            None => Self::NoRemote,
            Some(_) if directory_exists => Self::Present,
            Some(remote) => Self::Clone(remote),
        }
    }
}

/// A zstd compression level an export accepts.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ProjectArchiveCompressionLevel(i32);

impl ProjectArchiveCompressionLevel {
    pub const DEFAULT: Self = Self(19);
    const RANGE: std::ops::RangeInclusive<i32> = 1..=22;

    pub fn try_new(value: i32) -> Result<Self, ProjectArchiveCompressionLevelError> {
        if Self::RANGE.contains(&value) {
            Ok(Self(value))
        } else {
            Err(ProjectArchiveCompressionLevelError { value })
        }
    }

    #[must_use]
    pub const fn value(self) -> i32 {
        self.0
    }
}

impl Default for ProjectArchiveCompressionLevel {
    fn default() -> Self {
        Self::DEFAULT
    }
}

#[derive(Clone, Debug, Error, Eq, PartialEq)]
#[error("compression level {value} is outside 1 through 22")]
pub struct ProjectArchiveCompressionLevelError {
    value: i32,
}

/// `<date>-<directory name>.tar.zst`, the file a single export writes unless given an output
/// path; a project at a filesystem root takes its ID instead.
#[must_use]
pub fn project_archive_file_name(date: jiff::civil::Date, project: &Project) -> String {
    let name = project.path().as_path().file_name().map_or_else(
        || project.id().to_string(),
        |name| name.to_string_lossy().into_owned(),
    );
    format!("{date}-{name}.tar.zst")
}

/// `<date>-managed-projects.tar`, the file a full export writes unless given an output path.
#[must_use]
pub fn full_export_file_name(date: jiff::civil::Date) -> String {
    format!("{date}-managed-projects.tar")
}

/// Where a project's archive sits inside a full export: its directory relative to `home`, or
/// to the filesystem root outside it, with `.tar.zst` appended.
#[must_use]
pub fn full_export_member_name(project: &Project, home: &Path) -> PathBuf {
    let path = project.path().as_path();
    let relative = path.strip_prefix(home).unwrap_or(path);
    let mut name = relative
        .components()
        .filter_map(|component| match component {
            Component::Normal(part) => Some(part),
            _ => None,
        })
        .collect::<PathBuf>()
        .into_os_string();
    if name.is_empty() {
        name.push(project.id().as_ref());
    }
    name.push(".tar.zst");
    name.into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        ProjectMuxSessionName, ProjectName, ProjectPath, ProjectPauseSelector, ProjectStatus,
    };

    fn project(id: &str, path: &str, status: ProjectStatus, remote: Option<&str>) -> Project {
        Project::new(
            ProjectId::try_new(id.to_owned()).unwrap(),
            ProjectName::try_new(id.to_lowercase()).unwrap(),
            ProjectMuxSessionName::try_new(id.to_lowercase()).unwrap(),
            ProjectPath::try_new(path.into()).unwrap(),
            None,
            status,
        )
        .with_git_remote(remote.map(|remote| ProjectGitRemote::try_new(remote.to_owned()).unwrap()))
    }

    fn id(value: &str) -> ProjectId {
        ProjectId::try_new(value.to_owned()).unwrap()
    }

    fn ids(projects: &[&Project]) -> Vec<String> {
        projects
            .iter()
            .map(|project| project.id().to_string())
            .collect()
    }

    fn catalogue() -> Vec<Project> {
        vec![
            project(
                "ACT",
                "/home/u/projects/act",
                ProjectStatus::Active,
                Some("git@x:act"),
            ),
            project("PAU", "/home/u/projects/pau", ProjectStatus::PAUSED, None),
            project(
                "OFF",
                "/home/u/projects/off",
                ProjectStatus::Unmanaged { paused: None },
                Some("git@x:off"),
            ),
            project(
                "NST",
                "/home/u/projects/act/nested",
                ProjectStatus::Active,
                None,
            )
            .with_include_in_full_export(false),
        ]
    }

    #[test]
    fn clone_selects_managed_projects_and_refuses_unknown_or_unmanaged_ids() {
        let projects = catalogue();

        let all = select_clone_projects(&projects, &ProjectCheckoutSelection::All).unwrap();
        assert_eq!(ids(&all), ["ACT", "PAU", "NST"]);
        let one =
            select_clone_projects(&projects, &ProjectCheckoutSelection::One(id("PAU"))).unwrap();
        assert_eq!(ids(&one), ["PAU"]);
        assert_eq!(
            select_clone_projects(&projects, &ProjectCheckoutSelection::One(id("OFF"))),
            Err(ProjectCheckoutSelectionError::Unmanaged(id("OFF")))
        );
        assert_eq!(
            select_clone_projects(&projects, &ProjectCheckoutSelection::One(id("ZZZ"))),
            Err(ProjectCheckoutSelectionError::NotFound(id("ZZZ")))
        );
    }

    #[test]
    fn clone_step_skips_projects_without_a_remote_or_with_a_directory() {
        let projects = catalogue();
        let remote = projects[0].git_remote().unwrap();

        assert_eq!(
            ProjectCloneStep::new(&projects[0], false),
            ProjectCloneStep::Clone(remote)
        );
        assert_eq!(
            ProjectCloneStep::new(&projects[0], true),
            ProjectCloneStep::Present
        );
        assert_eq!(
            ProjectCloneStep::new(&projects[1], false),
            ProjectCloneStep::NoRemote
        );
    }

    #[test]
    fn full_export_takes_active_projects_that_include_themselves() {
        let mut projects = catalogue();
        projects.push(project(
            "AFF",
            "/home/u/clients/aff",
            ProjectStatus::Paused {
                by: ProjectPauseSelector::Affiliation,
            },
            None,
        ));

        assert_eq!(ids(&select_full_export_projects(&projects)), ["ACT"]);
    }

    #[test]
    fn the_innermost_managed_project_holds_a_path() {
        let projects = catalogue();
        let found = |path: &str| {
            find_managed_project_containing(&projects, Path::new(path))
                .map(|project| project.id().to_string())
        };

        assert_eq!(found("/home/u/projects/act/src"), Some("ACT".to_owned()));
        assert_eq!(
            found("/home/u/projects/act/nested/src"),
            Some("NST".to_owned())
        );
        assert_eq!(found("/home/u/projects/active"), None);
        assert_eq!(found("/home/u/projects/off"), None);
    }

    #[test]
    fn a_worktree_beside_a_checkout_belongs_to_the_checkout_project() {
        let mut projects = catalogue();
        projects.push(project(
            "DOT",
            "/home/u/projects/act.web",
            ProjectStatus::Active,
            None,
        ));
        let found = |path: &str| {
            find_managed_project_for_directory(&projects, Path::new(path))
                .map(|project| project.id().to_string())
        };

        assert_eq!(
            found("/home/u/projects/act.mux-12/src"),
            Some("ACT".to_owned())
        );
        assert_eq!(
            found("/home/u/projects/act.mux-12/nested/src"),
            Some("NST".to_owned())
        );
        assert_eq!(
            found("/home/u/projects/act.web/src"),
            Some("DOT".to_owned())
        );
        assert_eq!(
            found("/home/u/projects/act.web.mux-3"),
            Some("DOT".to_owned())
        );
        assert_eq!(found("/home/u/projects/off.mux-1"), None);
        assert_eq!(found("/home/u/other.mux-1"), None);
    }

    #[test]
    fn archive_names_carry_the_date_and_the_project_directory() {
        let projects = catalogue();
        let date = jiff::civil::date(2026, 6, 14);
        let home = Path::new("/home/u");
        let outside = project("OPT", "/opt/tool", ProjectStatus::Active, None);
        let root = project("ROT", "/", ProjectStatus::Active, None);

        assert_eq!(
            project_archive_file_name(date, &projects[0]),
            "2026-06-14-act.tar.zst"
        );
        assert_eq!(
            project_archive_file_name(date, &root),
            "2026-06-14-ROT.tar.zst"
        );
        assert_eq!(
            full_export_file_name(date),
            "2026-06-14-managed-projects.tar"
        );
        assert_eq!(
            full_export_member_name(&projects[3], home),
            PathBuf::from("projects/act/nested.tar.zst")
        );
        assert_eq!(
            full_export_member_name(&outside, home),
            PathBuf::from("opt/tool.tar.zst")
        );
        assert_eq!(
            full_export_member_name(&root, home),
            PathBuf::from("ROT.tar.zst")
        );
    }

    #[test]
    fn compression_levels_run_from_one_through_twenty_two() {
        assert!(ProjectArchiveCompressionLevel::try_new(0).is_err());
        assert_eq!(
            ProjectArchiveCompressionLevel::try_new(22).unwrap().value(),
            22
        );
        assert!(ProjectArchiveCompressionLevel::try_new(23).is_err());
    }
}
