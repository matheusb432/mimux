use std::{
    borrow::Cow,
    collections::BTreeMap,
    ffi::{OsStr, OsString},
    fs, io,
    io::Read as _,
    path::{Path, PathBuf},
};

use pwf_application::ports::project_task_files::{
    ProjectTaskFilesClient, ProjectTaskFilesRenameCommit, StagedProjectTaskFilesRename,
};
use pwf_models::project::ProjectIdentity;
use walkdir::{DirEntry, WalkDir};

use super::{
    MarkdownFile, ObsidianStoreError, project_snapshot_backup_path, project_snapshot_path,
    task_folder::TaskFolder,
};

const DIRECTORY_DEPTH_MAX: usize = 64;
const ENTRY_COUNT_MAX: usize = 100_000;

/// Adapts Obsidian project directories to application-owned task-file rename operations.
#[derive(Clone, Copy, Debug, Default)]
pub struct ObsidianProjectTaskFilesClient;

/// Holds a copied and rewritten project directory until both stores are ready to commit.
pub struct StagedProjectRename {
    source: PathBuf,
    destination: PathBuf,
    staging_directory: PathBuf,
    backup_directory: PathBuf,
    source_snapshot: ProjectRenameSnapshot,
}

impl ProjectTaskFilesClient for ObsidianProjectTaskFilesClient {
    type Error = ObsidianStoreError;
    type StagedRename = StagedProjectRename;

    fn destination_is_available(&self, destination: &Path) -> Result<bool, Self::Error> {
        match reject_occupied_destination(destination) {
            Ok(()) => Ok(true),
            Err(ObsidianStoreError::ProjectRenameDestinationExists { .. }) => Ok(false),
            Err(error) => Err(error),
        }
    }

    fn stage_project_rename(
        &self,
        source: &Path,
        destination: &Path,
        current: &ProjectIdentity,
        next: &ProjectIdentity,
    ) -> Result<Self::StagedRename, Self::Error> {
        stage(source, destination, current, next)
    }
}

/// Copies and rewrites one project directory without changing the source.
fn stage(
    source: &Path,
    destination: &Path,
    current: &ProjectIdentity,
    next: &ProjectIdentity,
) -> Result<StagedProjectRename, ObsidianStoreError> {
    reject_occupied_destination(destination)?;
    let source_name =
        source
            .file_name()
            .ok_or_else(|| ObsidianStoreError::ProjectRenameSourceNameMissing {
                path: source.to_path_buf(),
            })?;
    let parent =
        source
            .parent()
            .ok_or_else(|| ObsidianStoreError::ProjectRenameSourceParentMissing {
                path: source.to_path_buf(),
            })?;
    let destination_parent = destination.parent().ok_or_else(|| {
        ObsidianStoreError::ProjectRenameSourceParentMissing {
            path: destination.to_path_buf(),
        }
    })?;
    fs::create_dir_all(destination_parent).map_err(|source_error| {
        ObsidianStoreError::CreateProjectRenameStaging {
            path: destination_parent.to_path_buf(),
            source: source_error,
        }
    })?;
    // Staging beside the destination keeps the final install a same-filesystem rename.
    let staging_directory =
        destination_parent.join(sibling_name(source_name, ".pwf-rename-staging"));
    let backup_directory = parent.join(sibling_name(source_name, ".pwf-rename-backup"));
    reject_existing_staging(&staging_directory)?;
    reject_existing_backup(&backup_directory)?;
    let metadata = fs::symlink_metadata(source).map_err(|source_error| {
        ObsidianStoreError::InspectProjectRenamePath {
            path: source.to_path_buf(),
            source: source_error,
        }
    })?;
    if !metadata.is_dir() || metadata.file_type().is_symlink() {
        return Err(ObsidianStoreError::ProjectRenameSourceNotDirectory {
            path: source.to_path_buf(),
        });
    }

    let source_snapshot = ProjectRenameSnapshot::read(source)?;
    fs::create_dir(&staging_directory).map_err(|source_error| {
        ObsidianStoreError::CreateProjectRenameStaging {
            path: staging_directory.clone(),
            source: source_error,
        }
    })?;
    let staged = StagedProjectRename {
        source: source.to_path_buf(),
        destination: destination.to_path_buf(),
        staging_directory,
        backup_directory,
        source_snapshot,
    };
    if let Err(error) = copy_and_rewrite(&staged, current, next) {
        return match fs::remove_dir_all(&staged.staging_directory) {
            Ok(()) => Err(error),
            Err(source_error) => Err(ObsidianStoreError::RemoveProjectRenameStaging {
                path: staged.staging_directory,
                source: source_error,
            }),
        };
    }
    Ok(staged)
}

impl StagedProjectTaskFilesRename for StagedProjectRename {
    type Error = ObsidianStoreError;

    fn commit(self) -> Result<ProjectTaskFilesRenameCommit, Self::Error> {
        self.commit_with_backup_removal(|path| fs::remove_dir_all(path))
    }

    fn discard(self) -> Result<(), Self::Error> {
        fs::remove_dir_all(&self.staging_directory).map_err(|source_error| {
            ObsidianStoreError::RemoveProjectRenameStaging {
                path: self.staging_directory,
                source: source_error,
            }
        })
    }
}

impl StagedProjectRename {
    fn commit_with_backup_removal(
        self,
        remove_backup: impl FnOnce(&Path) -> io::Result<()>,
    ) -> Result<ProjectTaskFilesRenameCommit, ObsidianStoreError> {
        commit_staged_rename(self, remove_backup)
    }
}

fn commit_staged_rename(
    staged: StagedProjectRename,
    remove_backup: impl FnOnce(&Path) -> io::Result<()>,
) -> Result<ProjectTaskFilesRenameCommit, ObsidianStoreError> {
    let validated = reject_occupied_destination(&staged.destination)
        .and_then(|()| reject_existing_backup(&staged.backup_directory))
        .and_then(|()| staged.source_snapshot.validate(&staged.source));
    if let Err(error) = validated {
        staged.discard()?;
        return Err(error);
    }
    if let Err(source) = fs::rename(&staged.source, &staged.backup_directory) {
        let _ = fs::remove_dir_all(&staged.staging_directory);
        return Err(ObsidianStoreError::MoveProjectRenameSource {
            from: staged.source,
            to: staged.backup_directory,
            source,
        });
    }
    if let Err(error) = staged.source_snapshot.validate(&staged.backup_directory) {
        return rollback_failed_install(staged, io::Error::other(error));
    }
    let removed_empty_destination = match remove_empty_destination(&staged.destination) {
        Ok(removed) => removed,
        Err(source) => return rollback_failed_install(staged, source),
    };
    if let Err(source) = fs::rename(&staged.staging_directory, &staged.destination) {
        if removed_empty_destination {
            let _ = fs::create_dir(&staged.destination);
        }
        return rollback_failed_install(staged, source);
    }
    if let Err(error) = staged.source_snapshot.validate(&staged.backup_directory) {
        return Ok(ProjectTaskFilesRenameCommit::BackupRetained {
            path: staged.backup_directory,
            source: anyhow::Error::new(error),
        });
    }
    match remove_backup(&staged.backup_directory) {
        Ok(()) => Ok(ProjectTaskFilesRenameCommit::Complete),
        Err(source) => Ok(ProjectTaskFilesRenameCommit::BackupRetained {
            path: staged.backup_directory,
            source: anyhow::Error::new(source),
        }),
    }
}

fn rollback_failed_install(
    staged: StagedProjectRename,
    install_source: io::Error,
) -> Result<ProjectTaskFilesRenameCommit, ObsidianStoreError> {
    if let Err(restore_source) = fs::rename(&staged.backup_directory, &staged.source) {
        return Err(ObsidianStoreError::RestoreProjectRenameSource {
            source_path: staged.source,
            from: staged.staging_directory,
            to: staged.destination,
            install_source,
            restore_source,
        });
    }
    if let Err(cleanup_source) = fs::remove_dir_all(&staged.staging_directory) {
        return Err(ObsidianStoreError::RemoveRestoredProjectRenameStaging {
            path: staged.staging_directory,
            from: staged.source,
            to: staged.destination,
            install_source,
            cleanup_source,
        });
    }
    Err(ObsidianStoreError::InstallStagedProjectRename {
        from: staged.staging_directory,
        to: staged.destination,
        source: install_source,
    })
}

fn copy_and_rewrite(
    staged: &StagedProjectRename,
    current: &ProjectIdentity,
    next: &ProjectIdentity,
) -> Result<(), ObsidianStoreError> {
    copy_source(staged)?;
    staged.source_snapshot.validate(&staged.staging_directory)?;
    let snapshot_renames = [
        project_file_rename(staged, project_snapshot_path)?,
        project_file_rename(staged, project_snapshot_backup_path)?,
    ];
    rewrite_markdown(&staged.staging_directory, current, next, &snapshot_renames)
}

#[derive(PartialEq, Eq)]
struct ProjectRenameSnapshot(BTreeMap<PathBuf, Option<blake3::Hash>>);

impl ProjectRenameSnapshot {
    fn read(root: &Path) -> Result<Self, ObsidianStoreError> {
        let mut entries = BTreeMap::new();
        for (index, entry) in WalkDir::new(root)
            .max_depth(DIRECTORY_DEPTH_MAX + 1)
            .follow_links(false)
            .into_iter()
            .enumerate()
        {
            let entry = entry.map_err(|source| ObsidianStoreError::WalkProjectRenameSource {
                path: root.to_path_buf(),
                source,
            })?;
            if index > ENTRY_COUNT_MAX {
                return Err(ObsidianStoreError::ProjectRenameEntryLimit {
                    path: root.to_path_buf(),
                    limit: ENTRY_COUNT_MAX,
                });
            }
            if entry.depth() > DIRECTORY_DEPTH_MAX {
                return Err(ObsidianStoreError::ProjectRenameDepthLimit {
                    path: entry.path().to_path_buf(),
                    limit: DIRECTORY_DEPTH_MAX,
                });
            }
            let revision = project_entry_revision(&entry)?;
            let relative = entry.path().strip_prefix(root).map_err(|_| {
                ObsidianStoreError::ProjectRenameEntryUnsupported {
                    path: entry.path().to_path_buf(),
                }
            })?;
            entries.insert(relative.to_path_buf(), revision);
        }
        Ok(Self(entries))
    }

    fn validate(&self, root: &Path) -> Result<(), ObsidianStoreError> {
        if Self::read(root)? != *self {
            return Err(ObsidianStoreError::ProjectRenameSourceChanged {
                path: root.to_path_buf(),
            });
        }
        Ok(())
    }
}

fn project_entry_revision(
    entry: &walkdir::DirEntry,
) -> Result<Option<blake3::Hash>, ObsidianStoreError> {
    if entry.file_type().is_dir() {
        return Ok(None);
    }
    if !entry.file_type().is_file() {
        return Err(ObsidianStoreError::ProjectRenameEntryUnsupported {
            path: entry.path().to_path_buf(),
        });
    }
    project_file_revision(entry.path())
        .map(Some)
        .map_err(|source| ObsidianStoreError::ReadProjectRenameSnapshot {
            path: entry.path().to_path_buf(),
            source,
        })
}

fn project_file_revision(path: &Path) -> io::Result<blake3::Hash> {
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY);
    }
    let file = options.open(path)?;
    let metadata = file.metadata()?;
    if !metadata.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "rename source is not a regular file",
        ));
    }
    let mut hash = blake3::Hasher::new();
    hash.update_reader(file.take(metadata.len().saturating_add(1)))?;
    Ok(hash.finalize())
}

fn project_file_rename(
    staged: &StagedProjectRename,
    project_file_path: fn(&Path) -> Option<PathBuf>,
) -> Result<(OsString, OsString), ObsidianStoreError> {
    let current_path = project_file_path(&staged.source).ok_or_else(|| {
        ObsidianStoreError::ProjectSnapshotDirectoryNameMissing {
            path: staged.source.clone(),
        }
    })?;
    let next_path = project_file_path(&staged.destination).ok_or_else(|| {
        ObsidianStoreError::ProjectSnapshotDirectoryNameMissing {
            path: staged.destination.clone(),
        }
    })?;
    let current_name = current_path.file_name().ok_or_else(|| {
        ObsidianStoreError::ProjectSnapshotDirectoryNameMissing {
            path: staged.source.clone(),
        }
    })?;
    let next_name = next_path.file_name().ok_or_else(|| {
        ObsidianStoreError::ProjectSnapshotDirectoryNameMissing {
            path: staged.destination.clone(),
        }
    })?;
    Ok((current_name.to_os_string(), next_name.to_os_string()))
}

fn copy_source(staged: &StagedProjectRename) -> Result<(), ObsidianStoreError> {
    for (index, entry) in WalkDir::new(&staged.source)
        .min_depth(1)
        .max_depth(DIRECTORY_DEPTH_MAX + 1)
        .follow_links(false)
        .sort_by_file_name()
        .into_iter()
        .enumerate()
    {
        copy_source_entry(staged, index, entry)?;
    }
    Ok(())
}

fn copy_source_entry(
    staged: &StagedProjectRename,
    index: usize,
    entry: Result<DirEntry, walkdir::Error>,
) -> Result<(), ObsidianStoreError> {
    if index >= ENTRY_COUNT_MAX {
        return Err(ObsidianStoreError::ProjectRenameEntryLimit {
            path: staged.source.clone(),
            limit: ENTRY_COUNT_MAX,
        });
    }
    let entry = entry.map_err(|source| ObsidianStoreError::WalkProjectRenameSource {
        path: staged.source.clone(),
        source,
    })?;
    if entry.depth() > DIRECTORY_DEPTH_MAX {
        return Err(ObsidianStoreError::ProjectRenameDepthLimit {
            path: entry.path().to_path_buf(),
            limit: DIRECTORY_DEPTH_MAX,
        });
    }
    let relative = entry.path().strip_prefix(&staged.source).map_err(|_| {
        ObsidianStoreError::ProjectRenameEntryUnsupported {
            path: entry.path().to_path_buf(),
        }
    })?;
    let destination = staged.staging_directory.join(relative);
    if entry.file_type().is_dir() {
        return fs::create_dir(&destination).map_err(|source| {
            ObsidianStoreError::CreateStagedProjectRenameDirectory {
                path: destination,
                source,
            }
        });
    }
    if entry.file_type().is_file() {
        return fs::copy(entry.path(), &destination)
            .map(|_| ())
            .map_err(|source| ObsidianStoreError::CopyProjectRenameEntry {
                from: entry.path().to_path_buf(),
                to: destination,
                source,
            });
    }
    Err(ObsidianStoreError::ProjectRenameEntryUnsupported {
        path: entry.path().to_path_buf(),
    })
}

fn rewrite_markdown(
    staging_directory: &Path,
    current: &ProjectIdentity,
    next: &ProjectIdentity,
    project_file_renames: &[(OsString, OsString)],
) -> Result<(), ObsidianStoreError> {
    let mut markdown_paths = Vec::new();
    for (index, entry) in WalkDir::new(staging_directory)
        .min_depth(1)
        .max_depth(DIRECTORY_DEPTH_MAX)
        .follow_links(false)
        .sort_by_file_name()
        .into_iter()
        .enumerate()
    {
        if index >= ENTRY_COUNT_MAX {
            return Err(ObsidianStoreError::ProjectRenameEntryLimit {
                path: staging_directory.to_path_buf(),
                limit: ENTRY_COUNT_MAX,
            });
        }
        let entry = entry.map_err(|source| ObsidianStoreError::WalkProjectRenameSource {
            path: staging_directory.to_path_buf(),
            source,
        })?;
        if entry.file_type().is_file()
            && entry.path().extension().and_then(OsStr::to_str) == Some("md")
        {
            markdown_paths.push(entry.path().to_path_buf());
        }
    }

    let mut renames = Vec::new();
    for path in &markdown_paths {
        if let Some(rename) = plan_markdown_rename(path, current, next, project_file_renames)? {
            renames.push(rename);
        }
    }
    // A relocation keeps the identity, so task files keep their exact bytes.
    for path in markdown_paths.into_iter().filter(|_| current != next) {
        if !project_file_renames
            .iter()
            .any(|(current_name, _)| path == staging_directory.join(current_name))
        {
            rewrite_markdown_file(&path, current, next)?;
        }
    }
    for (source, destination) in renames {
        fs::rename(&source, &destination).map_err(|source_error| {
            ObsidianStoreError::RenameStagedProjectFile {
                from: source,
                to: destination,
                source: source_error,
            }
        })?;
    }
    for folder in TaskFolder::ALL {
        let folder = folder.path(staging_directory);
        if folder.is_dir() {
            rename_task_document_directories(&folder, current, next)?;
        }
    }
    Ok(())
}

/// Renames each `<OLD>-NNNN/` task documents directory in one task folder so it keeps following
/// its task.
fn rename_task_document_directories(
    staging_directory: &Path,
    current: &ProjectIdentity,
    next: &ProjectIdentity,
) -> Result<(), ObsidianStoreError> {
    if current.id() == next.id() {
        return Ok(());
    }
    let read_error = |source| ObsidianStoreError::ReadStagedProjectRenameFile {
        path: staging_directory.to_path_buf(),
        source,
    };
    let current_prefix = format!("{}-", current.id());
    for entry in fs::read_dir(staging_directory).map_err(read_error)? {
        let entry = entry.map_err(read_error)?;
        if !entry.file_type().map_err(read_error)?.is_dir() {
            continue;
        }
        let name = entry.file_name();
        let Some(number) = name
            .to_str()
            .and_then(|name| name.strip_prefix(&current_prefix))
            .filter(|number| number.len() == 4 && number.bytes().all(|byte| byte.is_ascii_digit()))
        else {
            continue;
        };
        let destination = staging_directory.join(format!("{}-{number}", next.id()));
        if destination.exists() {
            return Err(ObsidianStoreError::ProjectRenameFileExists { path: destination });
        }
        fs::rename(entry.path(), &destination).map_err(|source| {
            ObsidianStoreError::RenameStagedProjectFile {
                from: entry.path(),
                to: destination.clone(),
                source,
            }
        })?;
    }
    Ok(())
}

fn plan_markdown_rename(
    path: &Path,
    current: &ProjectIdentity,
    next: &ProjectIdentity,
    project_file_renames: &[(OsString, OsString)],
) -> Result<Option<(PathBuf, PathBuf)>, ObsidianStoreError> {
    let Some(name) = renamed_markdown_name(path, current, next, project_file_renames) else {
        return Ok(None);
    };
    let destination = path.with_file_name(name);
    if destination != path && destination.exists() {
        return Err(ObsidianStoreError::ProjectRenameFileExists { path: destination });
    }
    Ok(Some((path.to_path_buf(), destination)))
}

fn rewrite_markdown_file(
    path: &Path,
    current: &ProjectIdentity,
    next: &ProjectIdentity,
) -> Result<(), ObsidianStoreError> {
    let mut file = MarkdownFile::open(path).map_err(|source| {
        let source = source.into_io_error();
        if source.kind() == io::ErrorKind::InvalidData {
            ObsidianStoreError::StagedProjectRenameFileNotUtf8 {
                path: path.to_path_buf(),
            }
        } else {
            ObsidianStoreError::ReadStagedProjectRenameFile {
                path: path.to_path_buf(),
                source,
            }
        }
    })?;
    let rewritten = rewrite_markdown_text(file.source(), current, next);
    if rewritten != file.source() {
        file.replace_source(rewritten);
        file.save()
            .map_err(|source| ObsidianStoreError::WriteStagedProjectRenameFile {
                path: path.to_path_buf(),
                source: source.into_io_error(),
            })?;
    }
    Ok(())
}

fn rewrite_markdown_text(
    markdown: &str,
    current: &ProjectIdentity,
    next: &ProjectIdentity,
) -> String {
    let markers = MarkdownRewriteMarkers::new(current, next);
    let mut state = MarkdownRewriteState::default();
    let mut rewritten = String::with_capacity(markdown.len());

    for line in markdown.split_inclusive('\n') {
        let (body, newline) = line
            .strip_suffix('\n')
            .map_or((line, ""), |body| (body, "\n"));
        let (body, carriage_return) = body
            .strip_suffix('\r')
            .map_or((body, ""), |body| (body, "\r"));
        let body = rewrite_markdown_line(body, &mut state, &markers);
        rewritten.push_str(&body);
        rewritten.push_str(carriage_return);
        rewritten.push_str(newline);
    }
    rewritten
}

#[derive(Default)]
struct MarkdownRewriteState {
    frontmatter: bool,
    frontmatter_complete: bool,
}

struct MarkdownRewriteMarkers {
    current_project: String,
    current_project_quoted: String,
    next_project: String,
    current_task_id: String,
    next_task_id: String,
    current_link: String,
    next_link: String,
}

impl MarkdownRewriteMarkers {
    fn new(current: &ProjectIdentity, next: &ProjectIdentity) -> Self {
        Self {
            current_project: format!("project: {}", current.title()),
            current_project_quoted: format!(
                "project: {}",
                serde_json::Value::String(current.title().to_string())
            ),
            next_project: format!(
                "project: {}",
                serde_json::Value::String(next.title().to_string())
            ),
            current_task_id: format!("id: {}-", current.id()),
            next_task_id: format!("id: {}-", next.id()),
            current_link: format!("[[{}-", current.id()),
            next_link: format!("[[{}-", next.id()),
        }
    }
}

fn rewrite_markdown_line<'line>(
    body: &'line str,
    state: &mut MarkdownRewriteState,
    markers: &MarkdownRewriteMarkers,
) -> Cow<'line, str> {
    if !state.frontmatter_complete && body == "---" {
        update_frontmatter_state(state);
        return replace_current_link(Cow::Borrowed(body), markers);
    }
    let body = if state.frontmatter {
        rewrite_frontmatter_line(body, markers)
    } else {
        Cow::Borrowed(body)
    };
    replace_current_link(body, markers)
}

fn replace_current_link<'line>(
    body: Cow<'line, str>,
    markers: &MarkdownRewriteMarkers,
) -> Cow<'line, str> {
    if body.contains(&markers.current_link) {
        Cow::Owned(body.replace(&markers.current_link, &markers.next_link))
    } else {
        body
    }
}

fn update_frontmatter_state(state: &mut MarkdownRewriteState) {
    if state.frontmatter {
        state.frontmatter = false;
        state.frontmatter_complete = true;
        return;
    }
    state.frontmatter = true;
}

fn rewrite_frontmatter_line<'line>(
    body: &'line str,
    markers: &MarkdownRewriteMarkers,
) -> Cow<'line, str> {
    if body == markers.current_project || body == markers.current_project_quoted {
        return Cow::Owned(markers.next_project.clone());
    }
    if body.starts_with(&markers.current_task_id) {
        return Cow::Owned(body.replacen(&markers.current_task_id, &markers.next_task_id, 1));
    }
    Cow::Borrowed(body)
}

fn renamed_markdown_name(
    path: &Path,
    current: &ProjectIdentity,
    next: &ProjectIdentity,
    project_file_renames: &[(OsString, OsString)],
) -> Option<OsString> {
    let file_name = path.file_name()?;
    if let Some((_, next_name)) = project_file_renames
        .iter()
        .find(|(current_name, _)| file_name == current_name)
    {
        return Some(next_name.clone());
    }
    let file_name = file_name.to_str()?;
    let current_prefix = format!("{}-", current.id());
    file_name
        .strip_prefix(&current_prefix)
        .map(|suffix| OsString::from(format!("{}-{suffix}", next.id())))
}

fn sibling_name(source_name: &OsStr, suffix: &str) -> OsString {
    let mut name = OsString::from(".");
    name.push(source_name);
    name.push(suffix);
    name
}

/// Accepts a missing destination or an empty directory that the install replaces.
fn reject_occupied_destination(path: &Path) -> Result<(), ObsidianStoreError> {
    let inspect_error = |source| ObsidianStoreError::InspectProjectRenamePath {
        path: path.to_path_buf(),
        source,
    };
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(inspect_error(error)),
    };
    if metadata.is_dir() && fs::read_dir(path).map_err(inspect_error)?.next().is_none() {
        return Ok(());
    }
    Err(ObsidianStoreError::ProjectRenameDestinationExists {
        path: path.to_path_buf(),
    })
}

/// Removes an empty destination directory so that the staged directory can take its place.
fn remove_empty_destination(path: &Path) -> io::Result<bool> {
    match fs::remove_dir(path) {
        Ok(()) => Ok(true),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    }
}

fn reject_existing_staging(path: &Path) -> Result<(), ObsidianStoreError> {
    reject_existing(path, |path| {
        ObsidianStoreError::ProjectRenameStagingExists { path }
    })
}

fn reject_existing_backup(path: &Path) -> Result<(), ObsidianStoreError> {
    reject_existing(path, |path| ObsidianStoreError::ProjectRenameBackupExists {
        path,
    })
}

fn reject_existing(
    path: &Path,
    error: impl FnOnce(PathBuf) -> ObsidianStoreError,
) -> Result<(), ObsidianStoreError> {
    match path.try_exists() {
        Ok(false) => Ok(()),
        Ok(true) => Err(error(path.to_path_buf())),
        Err(source) => Err(ObsidianStoreError::InspectProjectRenamePath {
            path: path.to_path_buf(),
            source,
        }),
    }
}

#[cfg(test)]
mod tests {
    use std::{assert_matches, fs, io, path::Path};

    use pwf_models::project::{ProjectId, ProjectIdentity, ProjectName};

    use super::*;

    fn identity(id: &str, title: &str) -> ProjectIdentity {
        ProjectIdentity::new(
            ProjectId::try_new(id).unwrap(),
            ProjectName::try_new(title).unwrap(),
        )
    }

    fn write_fixture(source: &Path) {
        fs::create_dir_all(source).unwrap();
        fs::write(
            source.join("sample-app.md"),
            "---\nid: old\ntitle: sample-app\n---\n\n# Pending\n- [ ] [[OLD-0079]]\n- [x] [[OLD-NOTE-0001]]\n",
        )
        .unwrap();
        fs::write(
            source.join("OLD-0079.md"),
            "---\nid: OLD-0079\nproject: sample-app\nstatus: active\ncreated: 2026-07-01T12:00:00Z\n---\n\nKeep this body and bare OLD-0079 text unchanged.\n",
        )
        .unwrap();
        fs::write(
            source.join("OLD-NOTE-0001.md"),
            "---\nid: OLD-NOTE-0001\nproject: sample-app\nstatus: done\ncreated: 2026-06-01T12:00:00Z\ncompleted: 2026-06-02T12:00:00Z\n---\n\nCompleted body stays byte-for-byte.\n",
        )
        .unwrap();
        fs::write(source.join("OLD-0079.plan.md"), "# Plan\n").unwrap();
        fs::create_dir(source.join("OLD-0079")).unwrap();
        fs::write(source.join("OLD-0079/design.txt"), "notes\n").unwrap();
        fs::create_dir_all(source.join("done/OLD-0042")).unwrap();
        fs::write(
            source.join("done/OLD-0042.md"),
            "---\nid: OLD-0042\nproject: sample-app\nstatus: done\n---\n\nFinished.\n",
        )
        .unwrap();
        fs::write(source.join("done/OLD-0042/result.txt"), "kept\n").unwrap();
    }

    #[test]
    fn stage_rewrites_project_identity_without_changing_task_state_or_bodies() {
        let directory = tempfile::tempdir().unwrap();
        let source = directory.path().join("sample-app");
        let destination = directory.path().join("renamed-app");
        write_fixture(&source);

        let staged = stage(
            &source,
            &destination,
            &identity("OLD", "sample-app"),
            &identity("NEW", "renamed-app"),
        )
        .unwrap();

        assert!(staged.staging_directory.join("renamed-app.md").is_file());
        assert!(staged.staging_directory.join("NEW-0079.md").is_file());
        assert!(staged.staging_directory.join("NEW-NOTE-0001.md").is_file());
        assert!(!staged.staging_directory.join("OLD-0079.md").exists());
        assert!(staged.staging_directory.join("NEW-0079.plan.md").is_file());
        assert_eq!(
            fs::read_to_string(staged.staging_directory.join("NEW-0079/design.txt")).unwrap(),
            "notes\n"
        );
        assert!(!staged.staging_directory.join("OLD-0079").exists());
        assert_eq!(
            fs::read_to_string(staged.staging_directory.join("done/NEW-0042/result.txt")).unwrap(),
            "kept\n"
        );
        assert!(
            fs::read_to_string(staged.staging_directory.join("done/NEW-0042.md"))
                .unwrap()
                .starts_with("---\nid: NEW-0042\n")
        );
        assert!(!staged.staging_directory.join("done/OLD-0042").exists());
        assert_eq!(
            fs::read_to_string(staged.staging_directory.join("renamed-app.md")).unwrap(),
            "---\nid: old\ntitle: sample-app\n---\n\n# Pending\n- [ ] [[OLD-0079]]\n- [x] [[OLD-NOTE-0001]]\n"
        );
        assert_eq!(
            fs::read_to_string(staged.staging_directory.join("NEW-0079.md")).unwrap(),
            "---\nid: NEW-0079\nproject: \"renamed-app\"\nstatus: active\ncreated: 2026-07-01T12:00:00Z\n---\n\nKeep this body and bare OLD-0079 text unchanged.\n"
        );
        assert_eq!(
            fs::read_to_string(staged.staging_directory.join("NEW-NOTE-0001.md")).unwrap(),
            "---\nid: NEW-NOTE-0001\nproject: \"renamed-app\"\nstatus: done\ncreated: 2026-06-01T12:00:00Z\ncompleted: 2026-06-02T12:00:00Z\n---\n\nCompleted body stays byte-for-byte.\n"
        );
        assert!(source.is_dir());
        assert!(!destination.exists());
    }

    #[test]
    fn rename_preserves_quoted_project_metadata() {
        let directory = tempfile::tempdir().unwrap();
        let source = directory.path().join("old");
        let destination = directory.path().join("new");
        fs::create_dir(&source).unwrap();
        fs::write(
            source.join("OLD-0001.md"),
            concat!(
                "---\n",
                "id: OLD-0001\n",
                "project: \"Web: UI; #123\"\n",
                "title: \"Keep: the title\"\n",
                "---\n\n",
                "project: Web: UI; #123\n",
            ),
        )
        .unwrap();

        ObsidianProjectTaskFilesClient
            .stage_project_rename(
                &source,
                &destination,
                &identity("OLD", "Web: UI; #123"),
                &identity("NEW", "API: \"next\"; #456"),
            )
            .unwrap()
            .commit()
            .unwrap();

        let file = MarkdownFile::open(destination.join("NEW-0001.md")).unwrap();
        let metadata = file.frontmatter::<serde_json::Value>().unwrap().unwrap();
        assert_eq!(metadata["project"], "API: \"next\"; #456");
        assert_eq!(metadata["title"], "Keep: the title");
        assert_eq!(file.body(), "\nproject: Web: UI; #123\n");
    }

    #[test]
    fn commit_restores_source_when_installing_staging_directory_fails() {
        let directory = tempfile::tempdir().unwrap();
        let source = directory.path().join("sample-app");
        let destination = directory.path().join("renamed-app");
        write_fixture(&source);
        let staged = stage(
            &source,
            &destination,
            &identity("OLD", "sample-app"),
            &identity("NEW", "renamed-app"),
        )
        .unwrap();
        fs::remove_dir_all(&staged.staging_directory).unwrap();

        staged.commit().unwrap_err();

        assert!(source.join("OLD-0079.md").is_file());
        assert!(!destination.exists());
        assert!(
            !directory
                .path()
                .join(".sample-app.pwf-rename-backup")
                .exists()
        );
    }

    #[test]
    fn relocation_installs_identical_task_files_in_a_new_tree_or_empty_directory() {
        let directory = tempfile::tempdir().unwrap();
        let source = directory.path().join("repository").join(".pwf");
        write_fixture(&source);
        let task = fs::read(source.join("OLD-0079.md")).unwrap();
        let unchanged = identity("OLD", "sample-app");
        let nested = directory.path().join("vault").join("games").join("sample");

        let staged = stage(&source, &nested, &unchanged, &unchanged).unwrap();
        assert_matches!(
            staged.commit().unwrap(),
            ProjectTaskFilesRenameCommit::Complete
        );

        assert!(!source.exists());
        assert_eq!(fs::read(nested.join("OLD-0079.md")).unwrap(), task);
        let empty = directory.path().join("empty");
        fs::create_dir(&empty).unwrap();
        let staged = stage(&nested, &empty, &unchanged, &unchanged).unwrap();
        assert_matches!(
            staged.commit().unwrap(),
            ProjectTaskFilesRenameCommit::Complete
        );
        assert_eq!(fs::read(empty.join("OLD-0079.md")).unwrap(), task);
    }

    #[test]
    fn relocation_refuses_an_occupied_destination_and_keeps_the_source() {
        let directory = tempfile::tempdir().unwrap();
        let source = directory.path().join("sample-app");
        write_fixture(&source);
        let occupied = directory.path().join("occupied");
        fs::create_dir(&occupied).unwrap();
        fs::write(occupied.join("OTHER-0001.md"), "---\nid: OTHER-0001\n---\n").unwrap();
        let unchanged = identity("OLD", "sample-app");

        assert_matches!(
            stage(&source, &occupied, &unchanged, &unchanged).err(),
            Some(ObsidianStoreError::ProjectRenameDestinationExists { .. })
        );
        let empty = directory.path().join("later-filled");
        fs::create_dir(&empty).unwrap();
        let staged = stage(&source, &empty, &unchanged, &unchanged).unwrap();
        fs::write(empty.join("late.md"), "arrived after staging").unwrap();
        staged.commit().unwrap_err();

        assert!(source.join("OLD-0079.md").is_file());
        assert_eq!(fs::read_dir(&empty).unwrap().count(), 1);
    }

    #[test]
    fn backup_cleanup_failure_reports_committed_filesystem_state() {
        let directory = tempfile::tempdir().unwrap();
        let source = directory.path().join("sample-app");
        let destination = directory.path().join("renamed-app");
        write_fixture(&source);
        let staged = stage(
            &source,
            &destination,
            &identity("OLD", "sample-app"),
            &identity("NEW", "renamed-app"),
        )
        .unwrap();
        let backup = staged.backup_directory.clone();

        let outcome = staged
            .commit_with_backup_removal(|_| {
                Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "staged backup cleanup failure",
                ))
            })
            .unwrap();

        assert_matches!(
            outcome,
            ProjectTaskFilesRenameCommit::BackupRetained { path, .. } if path == backup
        );
        assert!(!source.exists());
        assert!(destination.join("NEW-0079.md").is_file());
        assert!(backup.join("OLD-0079.md").is_file());
    }

    #[test]
    fn rename_moves_the_generated_snapshot_with_the_project_directory_name() {
        let directory = tempfile::tempdir().unwrap();
        let source = directory.path().join("sample-app");
        let destination = directory.path().join("renamed-app");
        fs::create_dir(&source).unwrap();
        let snapshot = b"\xff";
        let snapshot_backup = b"\xfe";
        fs::write(source.join("sample-app.md"), snapshot).unwrap();
        fs::write(source.join("sample-app.backup.md"), snapshot_backup).unwrap();
        fs::write(
            source.join("OLD-0079.md"),
            "---\nid: OLD-0079\nproject: old-title\n---\n",
        )
        .unwrap();
        let staged = ObsidianProjectTaskFilesClient
            .stage_project_rename(
                &source,
                &destination,
                &identity("OLD", "old-title"),
                &identity("NEW", "new-title"),
            )
            .unwrap();
        staged.commit().unwrap();
        assert_eq!(
            fs::read(destination.join("renamed-app.md")).unwrap(),
            snapshot
        );
        assert_eq!(
            fs::read(destination.join("renamed-app.backup.md")).unwrap(),
            snapshot_backup
        );
        assert!(destination.join("NEW-0079.md").is_file());
        assert!(!destination.join("sample-app.md").exists());
        assert!(!destination.join("sample-app.backup.md").exists());
    }
    #[test]
    fn commit_rejects_source_edits_and_membership_changes() {
        for change in ["edit", "add", "remove", "directory"] {
            let root = tempfile::tempdir().unwrap();
            let source = root.path().join("old");
            let destination = root.path().join("new");
            write_fixture(&source);
            let staged = stage(
                &source,
                &destination,
                &identity("OLD", "sample-app"),
                &identity("NEW", "new"),
            )
            .unwrap();
            let staging = staged.staging_directory.clone();
            match change {
                "edit" => fs::write(source.join("OLD-0079.md"), "New user work").unwrap(),
                "add" => fs::write(source.join("extra.md"), "New user work").unwrap(),
                "remove" => fs::remove_file(source.join("OLD-0079.md")).unwrap(),
                _ => fs::create_dir(source.join("extra")).unwrap(),
            }
            assert!(staged.commit().is_err(), "accepted source change: {change}");
            assert!(source.is_dir());
            assert!(!destination.exists());
            assert!(!staging.exists());
            if change == "edit" {
                assert_eq!(
                    fs::read_to_string(source.join("OLD-0079.md")).unwrap(),
                    "New user work"
                );
            }
            if change == "add" {
                assert_eq!(
                    fs::read_to_string(source.join("extra.md")).unwrap(),
                    "New user work"
                );
            }
        }
    }
}
