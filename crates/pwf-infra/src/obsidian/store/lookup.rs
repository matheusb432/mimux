use std::sync::Arc;

use pwf_application::ports::task_vault::TaskGraphRecord;
use pwf_models::{project::Project, task::TaskId};

use super::{
    ObsidianStore, ObsidianStoreError,
    task_record::{task_graph_metadata, task_summary_metadata},
};
use crate::obsidian::{
    FrontmatterView, MarkdownFile,
    identity::{
        DuplicateTaskFiles, ProjectTaskFiles, TaskFile, TaskFileIdentity, TaskFileLocation,
        TaskRead, map_project_task_files,
    },
    note_frontmatter::parse_blocked_by,
    task_folder::read_task_folders,
};

impl ObsidianStore {
    pub(super) fn map_task_files<T>(
        &self,
        project: &Project,
        read: TaskRead,
        map: impl Fn(
            TaskId,
            Option<String>,
            &MarkdownFile,
            &FrontmatterView<'_>,
        ) -> Result<T, ObsidianStoreError>,
    ) -> Result<ProjectTaskFiles<(T, MarkdownFile)>, ObsidianStoreError> {
        let directory = self.tasks_path(project)?;
        if !directory
            .try_exists()
            .map_err(|source| ObsidianStoreError::ReadTaskFile { source })?
        {
            self.invalidate_task_index(&directory);
            return Ok(ProjectTaskFiles::default());
        }
        map_project_task_files(&directory, read, map)
    }

    pub(super) fn task_files_indexed(
        &self,
        directory: &std::path::Path,
    ) -> Result<Option<std::sync::Arc<[TaskFile]>>, ObsidianStoreError> {
        let Some(index) = &self.task_index else {
            return Ok(None);
        };
        index
            .read(directory, || {
                map_project_task_files(
                    directory,
                    TaskRead::Frontmatter,
                    |id, title, file, frontmatter| {
                        Ok(task_file_metadata(id, title, file, frontmatter))
                    },
                )
                .map(|files| TaskFile::with_duplicates(files.map(|(file, _)| file)))
            })
            .map(Some)
    }

    pub(super) fn task_file_for_project(
        &self,
        project: &Project,
        id: &TaskId,
    ) -> Result<Option<TaskFileIdentity>, ObsidianStoreError> {
        let directory = self.tasks_path(project)?;
        if !directory
            .try_exists()
            .map_err(|source| ObsidianStoreError::ReadTaskFile { source })?
        {
            self.invalidate_task_index(&directory);
            return Ok(None);
        }
        if let Some(files) = self.task_files_indexed(&directory)? {
            let Ok(position) = files.binary_search_by(|file| file.id.cmp(id)) else {
                return Ok(None);
            };
            let file = &files[position];
            return match &file.location {
                TaskFileLocation::Unique(path) => Ok(Some(TaskFileIdentity {
                    id: file.id.clone(),
                    path: path.clone(),
                })),
                TaskFileLocation::Duplicated(paths) => Err(DuplicateTaskFiles {
                    id: file.id.clone(),
                    paths: paths.to_vec(),
                }
                .into()),
            };
        }
        self.task_files_for_project(project)?.find(id)
    }

    pub(super) fn task_files_for_project(
        &self,
        project: &Project,
    ) -> Result<ProjectTaskFiles<TaskFileIdentity>, ObsidianStoreError> {
        self.map_task_files(project, TaskRead::Frontmatter, |id, _, file, _| {
            Ok(TaskFileIdentity {
                id,
                path: file.path().to_path_buf(),
            })
        })
        .map(|files| files.map(|(identity, _)| identity))
    }

    /// Lists the IDs that several task files hold, which reads leave out.
    ///
    /// # Errors
    ///
    /// Fails when the task directory or a task file's identity cannot be read.
    pub fn list_duplicate_task_ids(
        &self,
        project: &Project,
    ) -> Result<Vec<DuplicateTaskFiles>, ObsidianStoreError> {
        self.map_task_files(project, TaskRead::Frontmatter, |_, _, _, _| Ok(()))
            .map(|files| files.duplicates)
    }

    pub(super) fn highest_task_id(
        &self,
        project: &Project,
    ) -> Result<Option<TaskId>, ObsidianStoreError> {
        let files = self.task_files_for_project(project)?;
        Ok(files
            .tasks
            .into_iter()
            .map(|task| task.id)
            .chain(files.duplicates.into_iter().map(|duplicate| duplicate.id))
            .max_by_key(TaskId::number))
    }

    pub(super) fn highest_named_task_id(
        &self,
        project: &Project,
    ) -> Result<Option<TaskId>, ObsidianStoreError> {
        let directory = self.tasks_path(project)?;
        let entries = match read_task_folders(&directory) {
            Ok(entries) => entries,
            Err(source) if source.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(source) => return Err(ObsidianStoreError::ReadTaskFile { source }),
        };
        let prefix = format!("{}-", project.id);
        let mut highest: Option<TaskId> = None;
        for entry in entries.take(NAMED_ENTRIES_MAX) {
            let entry = entry.map_err(|source| ObsidianStoreError::ReadTaskFile { source })?;
            let name = entry.file_name();
            let Some(id) = name.to_str().and_then(|name| named_task_id(name, &prefix)) else {
                continue;
            };
            if highest
                .as_ref()
                .is_none_or(|highest| highest.number() < id.number())
            {
                highest = Some(id);
            }
        }
        Ok(highest)
    }
}

/// Bounds the name scan of both task folders; a task directory holds at most 10,000 task files
/// plus their sidecars.
const NAMED_ENTRIES_MAX: usize = 100_000;

/// Reads `<PROJECT>-NNNN` from `<ID>.md`, `<ID>.plan.md`, `<ID>/`, or `<ID>.sync-conflict-...`.
fn named_task_id(name: &str, prefix: &str) -> Option<TaskId> {
    let id = name.get(..prefix.len() + 4)?;
    let rest = &name[id.len()..];
    (name.starts_with(prefix) && (rest.is_empty() || rest.starts_with('.')))
        .then(|| TaskId::try_new(id).ok())
        .flatten()
}

fn task_file_metadata(
    id: TaskId,
    title: Option<String>,
    file: &MarkdownFile,
    frontmatter: &FrontmatterView<'_>,
) -> TaskFile {
    // Summary errors must not poison identity or graph reads.
    let summary = task_summary_metadata(id.clone(), title.clone(), file, frontmatter)
        .ok()
        .map(|(summary, _)| summary);
    let graph = summary
        .as_ref()
        .map_or_else(
            || task_graph_metadata(title, file, frontmatter).map_err(Arc::new),
            |summary| {
                Ok(TaskGraphRecord {
                    title: summary.title.clone(),
                    status: summary.status,
                    blocked_by: parse_blocked_by(Some(frontmatter)),
                })
            },
        )
        .map(Arc::new);
    TaskFile {
        id,
        location: TaskFileLocation::Unique(file.path().to_path_buf()),
        summary: summary.map(Box::new),
        graph,
    }
}
