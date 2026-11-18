use std::{collections::btree_map::Entry, path::Path};

use pwf_application::ports::task_file_observer::{
    ObservedTaskFile, ObservedTaskFiles, TaskFileObserver,
};
use pwf_models::{project::Project, task::TaskId};

use super::{ObsidianStore, ObsidianStoreError, task_record::task_status};
use crate::{
    file_transaction::content_revision,
    obsidian::{
        MarkdownFile, identity::parse_task_metadata, project_snapshot_backup_path,
        project_snapshot_path, sync_artifact::is_sync_artifact, task_folder::read_task_folders,
    },
};

const TASK_FILE_BYTES_MAX: u64 = 4 * 1024 * 1024;
const TASK_FILES_MAX: usize = 10_000;

impl TaskFileObserver for ObsidianStore {
    type Error = ObsidianStoreError;

    /// Skips unreadable, oversized, unidentifiable, and duplicate-ID files, marking the result
    /// incomplete so that callers do not mistake them for deletions.
    fn observe_task_files(&self, project: &Project) -> Result<ObservedTaskFiles, Self::Error> {
        let directory = self.tasks_path(project)?;
        let excluded = [
            project_snapshot_path(&directory),
            project_snapshot_backup_path(&directory),
        ];
        let mut observed = ObservedTaskFiles {
            files: std::collections::BTreeMap::new(),
            complete: true,
        };
        let mut duplicates = Vec::new();
        for entry in read_task_folders(&directory)
            .map_err(|source| ObsidianStoreError::ReadTaskFile { source })?
        {
            let entry = entry.map_err(|source| ObsidianStoreError::ReadTaskFile { source })?;
            let path = entry.path();
            if path.extension().and_then(|extension| extension.to_str()) != Some("md")
                || excluded.iter().flatten().any(|excluded| path == *excluded)
                || is_sync_artifact(&path)
            {
                continue;
            }
            if observed.files.len() == TASK_FILES_MAX {
                observed.complete = false;
                break;
            }
            let (id, file) = match observe_task_file(&path) {
                ObservedPath::Task(id, file) => (id, file),
                ObservedPath::NotATask => continue,
                ObservedPath::Unreadable => {
                    observed.complete = false;
                    continue;
                }
            };
            match observed.files.entry(id) {
                Entry::Vacant(vacant) => {
                    vacant.insert(file);
                }
                Entry::Occupied(occupied) => duplicates.push(occupied.key().clone()),
            }
        }
        for id in duplicates {
            observed.files.remove(&id);
            observed.complete = false;
        }
        Ok(observed)
    }
}

enum ObservedPath {
    Task(TaskId, ObservedTaskFile),
    NotATask,
    Unreadable,
}

/// An editor saving a task in place briefly leaves the file empty or cut short; reading that as
/// "not a task" would report the task deleted and release its claim.
fn is_cut_short_before_frontmatter(source: &str) -> bool {
    let text = source.strip_prefix('\u{feff}').unwrap_or(source);
    text.trim().is_empty() || "---".starts_with(text)
}

fn observe_task_file(path: &Path) -> ObservedPath {
    if std::fs::metadata(path).map_or(true, |metadata| metadata.len() > TASK_FILE_BYTES_MAX) {
        return ObservedPath::Unreadable;
    }
    let Ok(file) = MarkdownFile::read_source(path) else {
        return ObservedPath::Unreadable;
    };
    if is_cut_short_before_frontmatter(file.source()) {
        return ObservedPath::Unreadable;
    }
    let frontmatter = match file.frontmatter_view() {
        Ok(Some(frontmatter)) => frontmatter,
        Ok(None) => return ObservedPath::NotATask,
        Err(_) => return ObservedPath::Unreadable,
    };
    let id = match parse_task_metadata(path, &frontmatter) {
        Ok(Some((id, _title))) => id,
        Ok(None) => return ObservedPath::NotATask,
        Err(_) => return ObservedPath::Unreadable,
    };
    let status = task_status(path, &frontmatter).ok();
    drop(frontmatter);
    let revision = content_revision(file.source().as_bytes());
    ObservedPath::Task(id, ObservedTaskFile { revision, status })
}
