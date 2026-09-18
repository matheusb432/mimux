use std::{
    cmp::Ordering,
    collections::{BTreeSet, VecDeque},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use anyhow::Context as _;
use mimux_models::{
    FileSearchMatch, FileSearchMatcher, FileSearchQuery, ProfileFileFilter, ProfileId,
    ProjectFileIgnoreMode, ProjectId, ProjectPath,
};

use super::{FileEntryKind, list_directory::AbsoluteDirectoryPath};
use crate::ports::{
    FileDirectoryEntry, FileSystem, FileSystemError, FileSystemErrorKind, ProjectFileVisibility,
};

pub const SEARCH_FILES_DEPTH_MAX: usize = 8;
pub const SEARCH_FILES_ENTRIES_INSPECTED_MAX: usize = 20_000;
pub const SEARCH_FILES_RESULTS_MAX: usize = 200;
pub const SEARCH_FILES_ELAPSED_MAX: Duration = Duration::from_secs(2);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SearchFilesDepth {
    Folder,
    Recursive,
}

#[derive(Debug)]
pub struct SearchFiles {
    pub scope: SearchFilesScope,
    pub query: FileSearchQuery,
    pub depth: SearchFilesDepth,
    pub show_hidden_files: bool,
}

#[derive(Debug)]
pub enum SearchFilesScope {
    Home,
    AbsolutePath(AbsoluteDirectoryPath),
    Project {
        project_id: ProjectId,
        path: AbsoluteDirectoryPath,
    },
    Profile(ProfileId),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SearchFileEntry {
    pub path: PathBuf,
    pub root_path: PathBuf,
    pub relative_path: String,
    pub project_id: Option<ProjectId>,
    pub name: String,
    pub kind: FileEntryKind,
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum SearchFilesIncompleteReason {
    DepthLimit,
    EntryLimit,
    ResultLimit,
    TimeLimit,
    LocationUnavailable,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SearchFilesResult {
    pub entries: Vec<SearchFileEntry>,
    pub incomplete_reasons: BTreeSet<SearchFilesIncompleteReason>,
}

#[derive(Debug, thiserror::Error)]
pub enum SearchFilesError {
    #[error("no home directory")]
    NoHomeDirectory,
    #[error("{message}")]
    NotFound { path: String, message: String },
    #[error("{message}")]
    PermissionDenied { path: String, message: String },
    #[error("{message}")]
    Unexpected { path: String, message: String },
    #[error("not a directory")]
    NotDirectory { path: String },
    #[error("project not found: {project_id}")]
    ProjectNotFound { project_id: ProjectId },
    #[error("profile not found: {profile_id}")]
    ProfileNotFound { profile_id: ProfileId },
    #[error("search path is outside the project root")]
    OutsideProjectRoot { path: String, project_root: String },
}

impl SearchFilesError {
    #[must_use]
    pub fn path(&self) -> &str {
        match self {
            Self::NoHomeDirectory | Self::ProjectNotFound { .. } | Self::ProfileNotFound { .. } => {
                ""
            }
            Self::NotFound { path, .. }
            | Self::PermissionDenied { path, .. }
            | Self::Unexpected { path, .. }
            | Self::NotDirectory { path }
            | Self::OutsideProjectRoot { path, .. } => path,
        }
    }

    fn from_file_system(path: &Path, error: FileSystemError) -> Self {
        let path = path.to_string_lossy().into_owned();
        match error.kind {
            FileSystemErrorKind::NotFound => Self::NotFound {
                path,
                message: error.message,
            },
            FileSystemErrorKind::PermissionDenied => Self::PermissionDenied {
                path,
                message: error.message,
            },
            FileSystemErrorKind::Unexpected => Self::Unexpected {
                path,
                message: error.message,
            },
        }
    }
}

#[cqrsy::query]
pub async fn execute(
    query: SearchFiles,
    file_system: &dyn FileSystem,
    project_file_visibility: &dyn ProjectFileVisibility,
    database: &sqlx::SqlitePool,
) -> Result<SearchFilesResult, SearchFilesError> {
    execute_with_limits(
        query,
        file_system,
        project_file_visibility,
        database,
        SearchFilesLimits::default(),
    )
    .await
}

async fn execute_with_limits(
    query: SearchFiles,
    file_system: &dyn FileSystem,
    project_file_visibility: &dyn ProjectFileVisibility,
    database: &sqlx::SqlitePool,
    limits: SearchFilesLimits,
) -> Result<SearchFilesResult, SearchFilesError> {
    let limits = SearchFilesLimits {
        depth_max: match query.depth {
            SearchFilesDepth::Folder => 0,
            SearchFilesDepth::Recursive => limits.depth_max,
        },
        ..limits
    };
    let root_specs = resolve_root_specs(query.scope, file_system, database).await?;
    let mut incomplete_reasons = BTreeSet::new();
    let roots = prepare_roots(root_specs, file_system, &mut incomplete_reasons)?;
    let entries = search_roots(
        roots,
        &query.query,
        query.show_hidden_files,
        file_system,
        project_file_visibility,
        limits,
        &mut incomplete_reasons,
    )?;
    Ok(SearchFilesResult {
        entries,
        incomplete_reasons,
    })
}

#[derive(Clone, Copy)]
struct SearchFilesLimits {
    depth_max: usize,
    entries_inspected_max: usize,
    results_max: usize,
    elapsed_max: Duration,
}

impl Default for SearchFilesLimits {
    fn default() -> Self {
        Self {
            depth_max: SEARCH_FILES_DEPTH_MAX,
            entries_inspected_max: SEARCH_FILES_ENTRIES_INSPECTED_MAX,
            results_max: SEARCH_FILES_RESULTS_MAX,
            elapsed_max: SEARCH_FILES_ELAPSED_MAX,
        }
    }
}

#[derive(Clone)]
struct ProjectSearchSettings {
    project_id: ProjectId,
    configured_root: ProjectPath,
    mode: ProjectFileIgnoreMode,
}

struct RootSpec {
    requested_path: PathBuf,
    project: Option<ProjectSearchSettings>,
    order: usize,
    required: bool,
}

#[derive(Clone)]
struct SearchRoot {
    path: PathBuf,
    project: Option<ProjectSearchSettings>,
    order: usize,
    required: bool,
}

async fn resolve_root_specs(
    scope: SearchFilesScope,
    file_system: &dyn FileSystem,
    database: &sqlx::SqlitePool,
) -> Result<Vec<RootSpec>, SearchFilesError> {
    match scope {
        SearchFilesScope::Home => Ok(vec![home_root(file_system)?]),
        SearchFilesScope::AbsolutePath(path) => Ok(vec![RootSpec {
            requested_path: path.as_path().to_path_buf(),
            project: None,
            order: 0,
            required: true,
        }]),
        SearchFilesScope::Project { project_id, path } => Ok(vec![RootSpec {
            requested_path: path.as_path().to_path_buf(),
            project: Some(project_settings(project_id, database).await?),
            order: 0,
            required: true,
        }]),
        SearchFilesScope::Profile(profile_id) => {
            profile_root_specs(profile_id, file_system, database).await
        }
    }
}

fn home_root(file_system: &dyn FileSystem) -> Result<RootSpec, SearchFilesError> {
    Ok(RootSpec {
        requested_path: file_system
            .home_dir()
            .ok_or(SearchFilesError::NoHomeDirectory)?,
        project: None,
        order: 0,
        required: true,
    })
}

async fn project_settings(
    project_id: ProjectId,
    database: &sqlx::SqlitePool,
) -> Result<ProjectSearchSettings, SearchFilesError> {
    let row = sqlx::query!(
        r#"
        SELECT
            directory AS "directory!",
            file_ignore_mode AS "file_ignore_mode!"
        FROM project
        WHERE project_id = ?1
        "#,
        project_id.as_ref(),
    )
    .fetch_optional(database)
    .await
    .context("reading project file-search settings")
    .map_err(|error| unexpected_database_error(error, Path::new("")))?
    .ok_or_else(|| SearchFilesError::ProjectNotFound {
        project_id: project_id.clone(),
    })?;
    decode_project_settings(project_id, &row.directory, &row.file_ignore_mode)
}

async fn profile_root_specs(
    profile_id: ProfileId,
    file_system: &dyn FileSystem,
    database: &sqlx::SqlitePool,
) -> Result<Vec<RootSpec>, SearchFilesError> {
    let rows = sqlx::query!(
        r#"
        SELECT
            profile.file_filter AS "file_filter!",
            project.project_id AS "project_id?",
            project.directory AS "directory?",
            project.file_ignore_mode AS "file_ignore_mode?"
        FROM profile
        LEFT JOIN profile_project
          ON profile_project.profile_id = profile.profile_id
         AND profile_project.position IS NOT NULL
        LEFT JOIN project
          ON project.project_id = profile_project.project_id
         AND project.disabled_at IS NULL
        WHERE profile.profile_id = ?1
        ORDER BY profile_project.position
        "#,
        profile_id.as_ref(),
    )
    .fetch_all(database)
    .await
    .context("reading profile file-search scope")
    .map_err(|error| unexpected_database_error(error, Path::new("")))?;
    let Some(first) = rows.first() else {
        return Err(SearchFilesError::ProfileNotFound { profile_id });
    };
    let file_filter = first
        .file_filter
        .parse::<ProfileFileFilter>()
        .map_err(|error| unexpected_database_error(error, Path::new("")))?;
    if file_filter == ProfileFileFilter::AllFiles {
        return Ok(vec![home_root(file_system)?]);
    }

    rows.into_iter()
        .enumerate()
        .filter_map(|(order, row)| {
            let (project_id, directory) = row.project_id.zip(row.directory)?;
            Some((order, project_id, directory, row.file_ignore_mode?))
        })
        .map(|(order, project_id, directory, mode)| {
            let project_id = ProjectId::try_new(project_id)
                .map_err(|error| unexpected_database_error(error, Path::new(&directory)))?;
            let project = decode_project_settings(project_id, &directory, &mode)?;
            Ok(RootSpec {
                requested_path: PathBuf::from(directory),
                project: Some(project),
                order,
                required: false,
            })
        })
        .collect()
}

fn decode_project_settings(
    project_id: ProjectId,
    directory: &str,
    mode: &str,
) -> Result<ProjectSearchSettings, SearchFilesError> {
    let configured_root = ProjectPath::try_new(directory)
        .map_err(|error| unexpected_database_error(error, Path::new(directory)))?;
    let mode = ProjectFileIgnoreMode::try_from(mode)
        .map_err(|error| unexpected_database_error(error, Path::new(directory)))?;
    Ok(ProjectSearchSettings {
        project_id,
        configured_root,
        mode,
    })
}

fn unexpected_database_error(error: impl std::fmt::Display, path: &Path) -> SearchFilesError {
    SearchFilesError::Unexpected {
        path: path.to_string_lossy().into_owned(),
        message: error.to_string(),
    }
}

fn prepare_roots(
    specs: Vec<RootSpec>,
    file_system: &dyn FileSystem,
    incomplete_reasons: &mut BTreeSet<SearchFilesIncompleteReason>,
) -> Result<Vec<SearchRoot>, SearchFilesError> {
    specs
        .into_iter()
        .filter_map(|spec| {
            let required = spec.required;
            match prepare_root(spec, file_system) {
                Ok(root) => Some(Ok(root)),
                Err(_) if !required => {
                    incomplete_reasons.insert(SearchFilesIncompleteReason::LocationUnavailable);
                    None
                }
                Err(error) => Some(Err(error)),
            }
        })
        .collect()
}

fn prepare_root(
    spec: RootSpec,
    file_system: &dyn FileSystem,
) -> Result<SearchRoot, SearchFilesError> {
    let opened = file_system
        .open(&spec.requested_path)
        .map_err(|error| SearchFilesError::from_file_system(&spec.requested_path, error))?;
    if !opened.metadata().is_dir {
        return Err(SearchFilesError::NotDirectory {
            path: spec.requested_path.to_string_lossy().into_owned(),
        });
    }
    let path = opened.path().to_path_buf();
    if let Some(project) = spec.project.as_ref() {
        let project_root = file_system
            .open(project.configured_root.as_path())
            .map_err(|error| {
                SearchFilesError::from_file_system(project.configured_root.as_path(), error)
            })?;
        if !project_root.metadata().is_dir {
            return Err(SearchFilesError::NotDirectory {
                path: project.configured_root.to_string(),
            });
        }
        if !path.starts_with(project_root.path()) {
            return Err(SearchFilesError::OutsideProjectRoot {
                path: path.to_string_lossy().into_owned(),
                project_root: project_root.path().to_string_lossy().into_owned(),
            });
        }
    }

    Ok(SearchRoot {
        path,
        project: spec.project,
        order: spec.order,
        required: spec.required,
    })
}

struct QueuedDirectory {
    root: SearchRoot,
    path: PathBuf,
    depth: usize,
}

struct RankedEntry {
    entry: SearchFileEntry,
    matched: FileSearchMatch,
    depth: usize,
    root_order: usize,
    normalized_path: String,
}

fn search_roots(
    roots: Vec<SearchRoot>,
    query: &FileSearchQuery,
    show_hidden_files: bool,
    file_system: &dyn FileSystem,
    project_file_visibility: &dyn ProjectFileVisibility,
    limits: SearchFilesLimits,
    incomplete_reasons: &mut BTreeSet<SearchFilesIncompleteReason>,
) -> Result<Vec<SearchFileEntry>, SearchFilesError> {
    let started = Instant::now();
    let matcher = FileSearchMatcher::default();
    let mut directories = roots
        .into_iter()
        .map(|root| QueuedDirectory {
            path: root.path.clone(),
            root,
            depth: 0,
        })
        .collect::<VecDeque<_>>();
    let mut inspected = 0_usize;
    let mut ranked = Vec::new();

    'walk: while let Some(directory) = directories.pop_front() {
        if started.elapsed() >= limits.elapsed_max {
            incomplete_reasons.insert(SearchFilesIncompleteReason::TimeLimit);
            break;
        }
        let Some(remaining) = limits.entries_inspected_max.checked_sub(inspected) else {
            incomplete_reasons.insert(SearchFilesIncompleteReason::EntryLimit);
            break;
        };
        if remaining == 0 {
            incomplete_reasons.insert(SearchFilesIncompleteReason::EntryLimit);
            break;
        }

        let opened = match file_system.open(&directory.path) {
            Ok(opened)
                if opened.metadata().is_dir && opened.path().starts_with(&directory.root.path) =>
            {
                opened
            }
            Ok(_) => {
                if directory.depth == 0 && directory.root.required {
                    return Err(SearchFilesError::NotDirectory {
                        path: directory.path.to_string_lossy().into_owned(),
                    });
                }
                incomplete_reasons.insert(SearchFilesIncompleteReason::LocationUnavailable);
                continue;
            }
            Err(error) => {
                if directory.depth == 0 && directory.root.required {
                    return Err(SearchFilesError::from_file_system(&directory.path, error));
                }
                incomplete_reasons.insert(SearchFilesIncompleteReason::LocationUnavailable);
                continue;
            }
        };
        let bounded = match opened.read_dir_bounded(remaining) {
            Ok(entries) => entries,
            Err(error) => {
                if directory.depth == 0 && directory.root.required {
                    return Err(SearchFilesError::from_file_system(&directory.path, error));
                }
                incomplete_reasons.insert(SearchFilesIncompleteReason::LocationUnavailable);
                continue;
            }
        };
        inspected = inspected.saturating_add(bounded.entries.len());
        let mut entries = bounded.entries;
        entries.retain(|entry| show_hidden_files || !entry.name.starts_with('.'));
        let entries = visible_entries(
            &directory.root,
            opened.path(),
            entries,
            project_file_visibility,
        );
        let entry_limit_reached = bounded.has_more;

        for entry in entries {
            if started.elapsed() >= limits.elapsed_max {
                incomplete_reasons.insert(SearchFilesIncompleteReason::TimeLimit);
                break 'walk;
            }
            inspect_entry(
                entry,
                &directory,
                query,
                &matcher,
                limits.depth_max,
                &mut directories,
                &mut ranked,
                incomplete_reasons,
            );
        }
        if entry_limit_reached
            || (inspected == limits.entries_inspected_max && !directories.is_empty())
        {
            incomplete_reasons.insert(SearchFilesIncompleteReason::EntryLimit);
            break;
        }
    }

    ranked.sort_by(compare_ranked_entries);
    if ranked.len() > limits.results_max {
        incomplete_reasons.insert(SearchFilesIncompleteReason::ResultLimit);
        ranked.truncate(limits.results_max);
    }
    Ok(ranked.into_iter().map(|ranked| ranked.entry).collect())
}

fn visible_entries(
    root: &SearchRoot,
    directory: &Path,
    entries: Vec<FileDirectoryEntry>,
    project_file_visibility: &dyn ProjectFileVisibility,
) -> Vec<FileDirectoryEntry> {
    let Some(project) = root.project.as_ref() else {
        return entries;
    };
    project_file_visibility.visible_entries(
        &project.project_id,
        project.configured_root.as_path(),
        directory,
        project.mode,
        entries,
    )
}

#[allow(clippy::too_many_arguments)]
fn inspect_entry(
    entry: FileDirectoryEntry,
    directory: &QueuedDirectory,
    query: &FileSearchQuery,
    matcher: &FileSearchMatcher,
    depth_max: usize,
    directories: &mut VecDeque<QueuedDirectory>,
    ranked: &mut Vec<RankedEntry>,
    incomplete_reasons: &mut BTreeSet<SearchFilesIncompleteReason>,
) {
    let entry_depth = directory.depth.saturating_add(1);
    let path = directory.path.join(&entry.name);
    let relative_path = path
        .strip_prefix(&directory.root.path)
        .unwrap_or(&path)
        .to_string_lossy()
        .into_owned();
    let kind = FileEntryKind::from_metadata(entry.is_symlink, entry.metadata.as_ref());
    if depth_max != 0 && kind == FileEntryKind::Directory {
        if entry_depth < depth_max {
            directories.push_back(QueuedDirectory {
                root: directory.root.clone(),
                path: path.clone(),
                depth: entry_depth,
            });
        } else {
            incomplete_reasons.insert(SearchFilesIncompleteReason::DepthLimit);
        }
    }
    let Some(search_match) = matcher.match_path(query, &entry.name, &relative_path) else {
        return;
    };
    ranked.push(RankedEntry {
        entry: SearchFileEntry {
            path,
            root_path: directory.root.path.clone(),
            relative_path: relative_path.clone(),
            project_id: directory
                .root
                .project
                .as_ref()
                .map(|project| project.project_id.clone()),
            name: entry.name,
            kind,
        },
        matched: search_match,
        depth: entry_depth,
        root_order: directory.root.order,
        normalized_path: relative_path.to_lowercase(),
    });
}

fn compare_ranked_entries(left: &RankedEntry, right: &RankedEntry) -> Ordering {
    right
        .matched
        .kind()
        .precedence()
        .cmp(&left.matched.kind().precedence())
        .then_with(|| right.matched.score().cmp(&left.matched.score()))
        .then_with(|| left.depth.cmp(&right.depth))
        .then_with(|| left.root_order.cmp(&right.root_order))
        .then_with(|| left.normalized_path.cmp(&right.normalized_path))
        .then_with(|| left.entry.relative_path.cmp(&right.entry.relative_path))
}

#[cfg(test)]
mod tests {
    #[cfg(unix)]
    use std::os::unix::fs::symlink;
    use std::{path::Path, time::Duration};

    use mimux_models::{FileSearchQuery, ProfileFileFilter, ProjectFileIgnoreMode, ProjectId};

    use super::*;
    use crate::{
        files::{
            search_files,
            test_support::{TempFileSystem, TestDatabase, project},
        },
        ports::{FileDirectoryEntry, ProjectFileVisibility},
    };

    struct PassThroughVisibility;

    impl ProjectFileVisibility for PassThroughVisibility {
        fn visible_entries(
            &self,
            _project_id: &ProjectId,
            _configured_root: &Path,
            _directory: &Path,
            _mode: ProjectFileIgnoreMode,
            entries: Vec<FileDirectoryEntry>,
        ) -> Vec<FileDirectoryEntry> {
            entries
        }
    }

    async fn search_home(home: &Path, query: &str, limits: SearchFilesLimits) -> SearchFilesResult {
        let database = TestDatabase::new().await;
        execute_with_limits(
            SearchFiles {
                show_hidden_files: false,
                depth: SearchFilesDepth::Recursive,
                scope: SearchFilesScope::Home,
                query: FileSearchQuery::try_new(query).unwrap(),
            },
            &TempFileSystem::new(home),
            &PassThroughVisibility,
            database.pool(),
            limits,
        )
        .await
        .unwrap()
    }

    #[tokio::test]
    async fn folder_search_finds_unloaded_names_without_searching_children() {
        let home = tempfile::tempdir().unwrap();
        std::fs::create_dir(home.path().join("child")).unwrap();
        for index in 0..250 {
            std::fs::write(home.path().join(format!("entry-{index:03}")), "").unwrap();
        }
        std::fs::write(home.path().join("needle.txt"), "").unwrap();
        std::fs::write(home.path().join("child/needle.txt"), "").unwrap();
        let database = TestDatabase::new().await;
        let result = search_files::execute(
            SearchFiles {
                show_hidden_files: false,
                scope: SearchFilesScope::Home,
                query: FileSearchQuery::try_new("needle").unwrap(),
                depth: SearchFilesDepth::Folder,
            },
            &TempFileSystem::new(home.path()),
            &PassThroughVisibility,
            database.pool(),
        )
        .await
        .unwrap();
        assert_eq!(result.entries.len(), 1);
        assert_eq!(result.entries[0].relative_path, "needle.txt");
        assert!(result.incomplete_reasons.is_empty());
    }

    #[tokio::test]
    async fn ranks_exact_name_then_name_then_relative_path_case_insensitively() {
        let home = tempfile::tempdir().unwrap();
        std::fs::write(home.path().join("TARGET"), "exact").unwrap();
        std::fs::write(home.path().join("target-notes.md"), "name").unwrap();
        let path_match = home.path().join("target-area");
        std::fs::create_dir(&path_match).unwrap();
        std::fs::write(path_match.join("notes.md"), "path").unwrap();

        let result = search_home(home.path(), "target", SearchFilesLimits::default()).await;

        assert_eq!(
            result
                .entries
                .iter()
                .map(|entry| entry.name.as_str())
                .collect::<Vec<_>>(),
            ["TARGET", "target-area", "target-notes.md", "notes.md"],
        );
        assert!(result.incomplete_reasons.is_empty());
        assert_eq!(result.entries[3].relative_path, "target-area/notes.md");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn returns_symlink_directories_without_descending_into_them() {
        let home = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        std::fs::write(outside.path().join("secret.txt"), "outside").unwrap();
        symlink(outside.path(), home.path().join("linked-secret")).unwrap();

        let result = search_home(home.path(), "secret", SearchFilesLimits::default()).await;

        assert_eq!(result.entries.len(), 1);
        assert_eq!(result.entries[0].name, "linked-secret");
        assert_eq!(result.entries[0].kind, FileEntryKind::SymlinkDirectory);
    }

    #[tokio::test]
    async fn reports_each_bound_that_makes_results_incomplete() {
        let home = tempfile::tempdir().unwrap();
        std::fs::write(home.path().join("needle-a"), "a").unwrap();
        std::fs::write(home.path().join("needle-b"), "b").unwrap();
        std::fs::write(home.path().join("needle-c"), "c").unwrap();

        let result = search_home(
            home.path(),
            "needle",
            SearchFilesLimits {
                depth_max: 1,
                entries_inspected_max: 2,
                results_max: 1,
                elapsed_max: Duration::from_secs(2),
            },
        )
        .await;

        assert_eq!(result.entries.len(), 1);
        assert!(
            result
                .incomplete_reasons
                .contains(&SearchFilesIncompleteReason::EntryLimit)
        );
        assert!(
            result
                .incomplete_reasons
                .contains(&SearchFilesIncompleteReason::ResultLimit)
        );
    }

    #[tokio::test]
    async fn marks_depth_limited_subtrees_without_descending() {
        let home = tempfile::tempdir().unwrap();
        let nested = home.path().join("one");
        std::fs::create_dir(&nested).unwrap();
        std::fs::write(nested.join("needle"), "inside").unwrap();

        let result = search_home(
            home.path(),
            "needle",
            SearchFilesLimits {
                depth_max: 1,
                ..SearchFilesLimits::default()
            },
        )
        .await;

        assert!(result.entries.is_empty());
        assert_eq!(
            result.incomplete_reasons,
            [SearchFilesIncompleteReason::DepthLimit].into(),
        );
    }

    #[tokio::test]
    async fn searches_ordered_profile_projects_and_keeps_missing_roots_partial() {
        let home = tempfile::tempdir().unwrap();
        let first = home.path().join("first");
        let second = home.path().join("second");
        std::fs::create_dir(&first).unwrap();
        std::fs::create_dir(&second).unwrap();
        std::fs::write(first.join("needle.txt"), "first").unwrap();
        std::fs::write(second.join("needle.txt"), "second").unwrap();
        let database = TestDatabase::new().await;
        database
            .create_profile("phone", ProfileFileFilter::ProfileProjects)
            .await;
        database
            .seed_projects("phone", &["FIR", "MISS", "SEC"])
            .await;
        database
            .store_projects(&[
                project(&first, "FIR"),
                project(home.path().join("missing"), "MISS"),
                project(&second, "SEC"),
            ])
            .await;
        let profile_id = database.profile_id("phone").await;

        let result = search_files::execute(
            SearchFiles {
                show_hidden_files: false,
                depth: SearchFilesDepth::Recursive,
                scope: SearchFilesScope::Profile(profile_id),
                query: FileSearchQuery::try_new("needle").unwrap(),
            },
            &TempFileSystem::new(home.path()),
            &PassThroughVisibility,
            database.pool(),
        )
        .await
        .unwrap();

        assert_eq!(
            result
                .entries
                .iter()
                .map(|entry| entry.project_id.as_ref().unwrap().as_ref())
                .collect::<Vec<_>>(),
            ["FIR", "SEC"],
        );
        assert!(
            result
                .incomplete_reasons
                .contains(&SearchFilesIncompleteReason::LocationUnavailable)
        );
    }
}
