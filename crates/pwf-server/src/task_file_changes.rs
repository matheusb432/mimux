//! Imports task-file edits made outside the server, such as editor saves or files a synchronizer
//! delivered from another box, into the change log, after resolving synchronizer conflict copies.

use std::{
    collections::{BTreeMap, BTreeSet},
    io,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use pwf_application::{
    ports::{
        project_task_location::ProjectTaskLocationClient as _,
        task_file_observer::ObservedTaskFiles, task_search::TaskSearchReader as _,
    },
    project::{
        get_project::{self, GetProjectError},
        list_projects,
    },
    task::{
        import_task_file_changes::{self, ImportTaskFileChanges, ImportTaskFileChangesError},
        resolve_task_conflict_copies::{
            self, ResolveTaskConflictCopies, ResolvedTaskConflictCopies,
        },
    },
};
use pwf_infra::obsidian::{ChangedTaskDirectories, TaskDirectoryWatcher};
use pwf_models::{
    project::{Project, ProjectId},
    task::TaskStatus,
};
use pwf_wire::{
    change::TaskChangeKind,
    project::{GetProject, ProjectStatusFilter},
    task::TaskFilePath,
};
use tokio::sync::watch;

use crate::AppState;

/// Rewatches directories and reconciles replacements or interrupted imports.
pub(crate) const RESYNC_INTERVAL: Duration = Duration::from_secs(30);
const WATCHED_PROJECTS_MAX: usize = 256;

#[derive(PartialEq, Eq)]
struct DirectoryIdentity {
    #[cfg(unix)]
    device: u64,
    #[cfg(unix)]
    inode: u64,
    #[cfg(not(unix))]
    created: std::time::SystemTime,
}

impl DirectoryIdentity {
    fn read(path: &Path) -> io::Result<Self> {
        let metadata = std::fs::metadata(path)?;
        if !metadata.is_dir() {
            return Err(io::Error::new(
                io::ErrorKind::NotADirectory,
                "not a task directory",
            ));
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt as _;
            Ok(Self {
                device: metadata.dev(),
                inode: metadata.ino(),
            })
        }
        #[cfg(not(unix))]
        {
            Ok(Self {
                created: metadata.created()?,
            })
        }
    }
}

struct WatchedProject {
    project: Project,
    directory: PathBuf,
    directory_identity: Option<DirectoryIdentity>,
    import_pending: bool,
    watch_failed: bool,
    /// `None` until the first import, which compares only with the change log.
    observed: Option<ObservedTaskFiles>,
    /// When each conflict copy still in the directory was first seen.
    conflict_copies: BTreeMap<TaskFilePath, Instant>,
    /// When the first copy left to the fleet's conflict resolver becomes this box's to resolve.
    conflict_copies_due: Option<tokio::time::Instant>,
    /// A resolution failed, so the next resync retries it.
    conflict_copies_failed: bool,
}

pub(crate) async fn run(state: AppState, interval: Duration, mut shutdown: watch::Receiver<bool>) {
    let mut watcher = match TaskDirectoryWatcher::new() {
        Ok(watcher) => watcher,
        Err(error) => {
            tracing::warn!(%error, "task-file edits will not reach change watchers");
            return;
        }
    };
    let mut projects: BTreeMap<ProjectId, WatchedProject> = BTreeMap::new();
    let mut resync = tokio::time::interval(interval);
    resync.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        let conflicts_due = projects
            .values()
            .filter_map(|entry| entry.conflict_copies_due)
            .min();
        let changed = tokio::select! {
            biased;
            () = stopping(&mut shutdown) => return,
            _ = resync.tick() => None,
            () = state.task_directories_changed.notified() => None,
            () = sleep_until(conflicts_due) => {
                recheck_conflict_copies(&state, &mut watcher, &mut projects, false).await;
                continue;
            }
            changed = watcher.changed() => Some(changed),
        };
        let Some(changed) = changed else {
            resync_projects(&state, &mut watcher, &mut projects).await;
            recheck_conflict_copies(&state, &mut watcher, &mut projects, true).await;
            continue;
        };
        for entry in projects.values_mut() {
            let affected = match &changed {
                ChangedTaskDirectories::All => true,
                ChangedTaskDirectories::Some(directories) => directories.contains(&entry.directory),
            };
            if affected {
                import(&state, &mut watcher, entry).await;
            }
        }
    }
}

async fn sleep_until(deadline: Option<tokio::time::Instant>) {
    match deadline {
        Some(deadline) => tokio::time::sleep_until(deadline).await,
        None => std::future::pending().await,
    }
}

/// Imports projects whose conflict copies became due; `failed` also retries failed resolutions.
async fn recheck_conflict_copies(
    state: &AppState,
    watcher: &mut TaskDirectoryWatcher,
    projects: &mut BTreeMap<ProjectId, WatchedProject>,
    failed: bool,
) {
    let now = tokio::time::Instant::now();
    let due = projects.values_mut().filter(|entry| {
        entry.conflict_copies_due.is_some_and(|due| due <= now)
            || (failed && entry.conflict_copies_failed)
    });
    for entry in due {
        import(state, watcher, entry).await;
    }
}

async fn stopping(shutdown: &mut watch::Receiver<bool>) {
    // A dropped sender also means the server is stopping.
    let _ = shutdown.wait_for(|stopping| *stopping).await;
}

async fn resync_projects(
    state: &AppState,
    watcher: &mut TaskDirectoryWatcher,
    projects: &mut BTreeMap<ProjectId, WatchedProject>,
) {
    let registered =
        match list_projects::execute(ProjectStatusFilter::IncludingPaused, &state.projects).await {
            Ok(registered) => registered,
            Err(error) => {
                tracing::warn!(%error, "listing projects for task-file watching failed");
                return;
            }
        };
    let mut current = BTreeMap::new();
    for project in registered.into_iter().take(WATCHED_PROJECTS_MAX) {
        match state.store.project_task_path(&project) {
            Ok(path) => {
                current.insert(project.id.clone(), (project, path.as_path().to_path_buf()));
            }
            Err(error) => {
                tracing::warn!(project = %project.id, %error, "resolving a task directory failed");
            }
        }
    }
    projects.retain(|id, entry| {
        let kept = current.contains_key(id);
        if !kept {
            watcher.unwatch(&entry.directory);
        }
        kept
    });
    for (id, (project, directory)) in current {
        if let Some(entry) = projects.get_mut(&id) {
            entry.project = project;
            if entry.directory != directory {
                // A relocation keeps every task file, so the previous observation stays valid.
                watcher.unwatch(&entry.directory);
                entry.directory = directory;
                entry.import_pending = true;
            }
            let watch_failed_before = entry.watch_failed;
            let identity = watch_project_directory(watcher, entry);
            entry.import_pending |= identity.is_none()
                || identity != entry.directory_identity
                || entry.watch_failed
                || watch_failed_before;
            if entry.import_pending {
                import(state, watcher, entry).await;
            }
            continue;
        }
        let entry = projects.entry(id).or_insert(WatchedProject {
            project,
            directory,
            directory_identity: None,
            import_pending: true,
            watch_failed: false,
            observed: None,
            conflict_copies: BTreeMap::new(),
            conflict_copies_due: None,
            conflict_copies_failed: false,
        });
        import(state, watcher, entry).await;
    }
}

fn watch_project_directory(
    watcher: &mut TaskDirectoryWatcher,
    entry: &mut WatchedProject,
) -> Option<DirectoryIdentity> {
    // Capture before watch setup so replacement during import is detected by the next resync.
    let identity = match DirectoryIdentity::read(&entry.directory) {
        Ok(identity) => Some(identity),
        Err(error) => {
            tracing::warn!(project = %entry.project.id, %error, "reading a task directory identity failed");
            None
        }
    };
    entry.watch_failed = match watcher.watch(&entry.directory) {
        Ok(()) => false,
        Err(error) => {
            tracing::warn!(project = %entry.project.id, %error, "watching a task directory failed");
            true
        }
    };
    identity
}

/// Holds the mutation guard so that server writes are logged before files are compared, and
/// so that a directory move under the guard is seen only before or after it completes.
async fn import(state: &AppState, watcher: &mut TaskDirectoryWatcher, entry: &mut WatchedProject) {
    entry.import_pending = true;
    let mutation_guard = state.mutations.clone().lock_owned().await;
    let query = GetProject::new(
        entry.project.id.clone(),
        ProjectStatusFilter::IncludingPaused,
    );
    entry.project = match get_project::execute(query, &state.projects).await {
        Ok(project) => project,
        Err(GetProjectError::ProjectNotFound { .. }) => return,
        Err(error) => {
            tracing::warn!(project = %entry.project.id, %error, "reading a watched project failed");
            return;
        }
    };
    if let Ok(path) = state.store.project_task_path(&entry.project)
        && path.as_path() != entry.directory
    {
        // A relocation keeps every task file, so comparing with the previous observation
        // reports only edits instead of every task as moved.
        watcher.unwatch(&entry.directory);
        entry.directory = path.as_path().to_path_buf();
    }
    let identity = watch_project_directory(watcher, entry);
    let store = state.store.clone();
    let log = state.task_changes.clone();
    let projects = state.projects.clone();
    let project = entry.project.clone();
    let previous = entry.observed.clone();
    let permitted = permitted_conflict_copies(state, entry);
    let runtime = tokio::runtime::Handle::current();
    // File decoding and search preparation can scan a whole project. Keep them off RPC workers.
    let imported = tokio::task::spawn_blocking(move || {
        let resolved = runtime.block_on(resolve_task_conflict_copies::execute(
            ResolveTaskConflictCopies {
                project: &project,
                permitted: permitted.as_ref(),
            },
            &store,
            &projects,
        ));
        file_tasks_by_status(&store, &project);
        refresh_search_records(&store, &project, previous.is_none());
        let imported = runtime.block_on(import_task_file_changes::execute(
            ImportTaskFileChanges {
                project: &project,
                previous: previous.as_ref(),
            },
            &store,
            &log,
        ));
        (mutation_guard, resolved, imported)
    })
    .await;
    if let Ok((_, resolved, _)) = &imported {
        match resolved {
            Ok(resolved) => {
                report_conflict_copies(
                    entry,
                    resolved,
                    state.replication_timing.conflict_copy_grace,
                );
            }
            Err(error) => tracing::warn!(%error, "resolving task conflict copies failed"),
        }
    }
    match imported {
        Ok((_mutation_guard, _, result)) => {
            let changes = match result {
                Ok(imported) => {
                    entry.observed = Some(imported.observed);
                    entry.import_pending = identity.is_none() || entry.watch_failed;
                    entry.directory_identity = identity;
                    imported.changes
                }
                Err(error) => {
                    tracing::warn!(project = %entry.project.id, %error, "importing task-file edits failed");
                    match error {
                        ImportTaskFileChangesError::Log {
                            committed_changes, ..
                        } => committed_changes,
                        ImportTaskFileChangesError::Observe { .. } => Vec::new(),
                    }
                }
            };
            for change in changes {
                if change.kind == TaskChangeKind::Deleted
                    || change.status.is_some_and(TaskStatus::is_closed)
                {
                    state.task_claims.release_closed(&change.task_id);
                }
                state.task_change_hub.publish(change);
            }
        }
        Err(error) => tracing::error!(%error, "task-file import worker failed"),
    }
}

fn refresh_search_records(
    store: &pwf_infra::obsidian::ObsidianStore,
    project: &Project,
    first_import: bool,
) {
    let refreshed = if first_import {
        store.read_search_records(project).map(|_| ())
    } else {
        store.refresh_search_records(project)
    };
    if let Err(error) = refreshed {
        tracing::warn!(%error, "refreshing task search text failed");
    }
}

/// Moves tasks whose folder does not match their status, which also files the tasks of a
/// directory written before finished tasks moved to `done/`. Moves keep each file's bytes, so
/// the import that follows reports no task change for them.
fn file_tasks_by_status(store: &pwf_infra::obsidian::ObsidianStore, project: &Project) {
    match store.file_tasks_by_status(project) {
        Ok(filed) => {
            if !filed.moved.is_empty() {
                tracing::info!(project = %project.id, tasks = filed.moved.len(), "filed tasks into the folders their statuses name");
            }
            for (task, error) in &filed.failed {
                tracing::warn!(project = %project.id, %task, %error, "filing a task by its status failed");
            }
        }
        Err(error) => {
            tracing::warn!(project = %project.id, %error, "filing tasks by status failed");
        }
    }
}

/// The fleet's conflict resolver acts on every copy at once; other boxes act only on copies it
/// has left for the grace period, such as while it is off or runs an older release.
fn permitted_conflict_copies(
    state: &AppState,
    entry: &WatchedProject,
) -> Option<BTreeSet<TaskFilePath>> {
    let config = state.replication.as_ref()?;
    if config.resolves_conflicts_first() {
        return None;
    }
    let grace = state.replication_timing.conflict_copy_grace;
    Some(
        entry
            .conflict_copies
            .iter()
            .filter(|(_, seen)| seen.elapsed() >= grace)
            .map(|(copy, _)| copy.clone())
            .collect(),
    )
}

fn report_conflict_copies(
    entry: &mut WatchedProject,
    resolved: &ResolvedTaskConflictCopies,
    grace: Duration,
) {
    let project = &entry.project.id;
    for renumbered in &resolved.renumbered {
        tracing::warn!(
            %project,
            copy = %renumbered.copy.as_path().display(),
            from = %renumbered.from,
            to = %renumbered.to,
            sidecars = renumbered.sidecars.len(),
            "renumbered a conflict copy that held a different task"
        );
    }
    for removed in &resolved.removed {
        tracing::info!(
            %project,
            copy = %removed.as_path().display(),
            "removed a conflict copy whose content another task file holds"
        );
    }
    let now = Instant::now();
    let mut remaining = BTreeMap::new();
    for (copy, reason) in &resolved.kept {
        if !entry.conflict_copies.contains_key(copy) {
            tracing::warn!(
                %project,
                copy = %copy.as_path().display(),
                ?reason,
                "a task conflict copy needs review: merge its edits by hand, then delete it"
            );
        }
        remaining.insert(copy.clone(), now);
    }
    let pending = resolved
        .waiting
        .iter()
        .chain(resolved.failed.iter().map(|(copy, _)| copy));
    for copy in pending {
        remaining.insert(copy.clone(), now);
    }
    for (copy, error) in &resolved.failed {
        tracing::warn!(%project, copy = %copy.as_path().display(), %error, "resolving a task conflict copy failed");
    }
    for (copy, seen) in &mut remaining {
        if let Some(first_seen) = entry.conflict_copies.get(copy) {
            *seen = *first_seen;
        }
    }
    entry.conflict_copies_due = resolved
        .waiting
        .iter()
        .filter_map(|copy| remaining.get(copy))
        .min()
        .map(|seen| tokio::time::Instant::from_std(*seen + grace));
    entry.conflict_copies = remaining;
    entry.conflict_copies_failed = !resolved.failed.is_empty();
}

#[cfg(test)]
mod tests;
