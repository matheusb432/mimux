use std::{
    collections::{BTreeMap, BTreeSet},
    io,
    path::{Path, PathBuf},
};

use pwf_application::ports::task_vault::{
    ExpectedTaskRevision, TaskMutationError, TaskRevisionState, TaskVault, TaskWrite, TaskWriteSet,
};
use pwf_models::{
    project::Project,
    task::{TaskId, TaskStatus},
};
use pwf_wire::{set_field::SetField, task::TaskAttachment};

use super::{ObsidianStore, ObsidianStoreError};
use crate::{
    file_transaction::{
        FileSnapshot, FileState, FileTransaction, FileTransactionError, MissingFileSnapshot,
        PresentFileSnapshot, rename_without_replacing, snapshot,
    },
    obsidian::{MarkdownFile, task_attachments::task_attachments, trash::task_trash_destinations},
};

/// Moves or deletes a task's documents directory once its task file transaction committed.
enum DirectoryRemoval {
    Delete(PathBuf),
    Move { from: PathBuf, to: PathBuf },
}

impl DirectoryRemoval {
    fn apply(self) -> Result<(), ObsidianStoreError> {
        let (path, result) = match self {
            Self::Delete(path) => {
                let result = std::fs::remove_dir_all(&path);
                (path, result)
            }
            Self::Move { from, to } => {
                let result = rename_without_replacing(&from, &to);
                (from, result)
            }
        };
        result.map_err(|source| ObsidianStoreError::TaskAttachmentDirectory { path, source })
    }
}

impl ObsidianStore {
    pub(super) fn commit_task_writes_impl(
        &self,
        project: &Project,
        writes: TaskWriteSet,
    ) -> Result<(), TaskMutationError<ObsidianStoreError>> {
        let files = self
            .task_files_for_project(project)
            .map_err(TaskMutationError::Store)?;
        let (expected, writes) = writes.into_parts();
        for expectation in &expected {
            files
                .reject_duplicate(&expectation.id)
                .map_err(TaskMutationError::Store)?;
        }
        let task_files: BTreeSet<PathBuf> = files
            .tasks
            .iter()
            .map(|task| task.path.clone())
            .chain(files.duplicate_paths().cloned())
            .collect();
        let task_paths: BTreeMap<_, _> = files
            .tasks
            .into_iter()
            .map(|task| (task.id, task.path))
            .collect();
        let mut notes = BTreeMap::new();
        let mut expected_by_path = BTreeMap::new();
        let mut transaction = FileTransaction::new();
        let mut directories = Vec::new();
        let status_changes: Vec<(TaskId, TaskStatus)> = writes
            .iter()
            .filter_map(|write| match write {
                TaskWrite::Patch { id, patch } => match patch.status {
                    SetField::Set(status) => Some((id.clone(), status)),
                    SetField::NoAction => None,
                },
                TaskWrite::DeleteNote { .. } => None,
            })
            .collect();
        for expectation in expected {
            let note = resolve_note(&task_paths, &expectation)?;
            expected_by_path.insert(note.path().to_path_buf(), expectation.clone());
            transaction
                .expect(FileSnapshot::Present(note.clone()))
                .map_err(|error| map_file_error(error, &expected_by_path))?;
            notes.insert(expectation.id, note);
        }
        for write in writes {
            self.prepare_task_write(project, &notes, &mut transaction, &mut directories, write)?;
        }
        let directory = self.tasks_path(project).map_err(TaskMutationError::Store)?;
        let result = transaction.commit();
        self.invalidate_task_index(&directory);
        result.map_err(|error| map_file_error(error, &expected_by_path))?;
        // A failure here leaves the task removed and its directory in place for manual cleanup.
        for removal in directories {
            removal.apply().map_err(TaskMutationError::Store)?;
        }
        let moved = status_changes
            .iter()
            .filter_map(|(id, status)| Some((id, notes.get(id)?.path(), *status)))
            .collect::<Vec<_>>();
        if !moved.is_empty() {
            // The status change already committed; a task left in the other folder is filed by
            // the next filing pass.
            let _ = self.file_changed_tasks(&directory, &task_files, &moved);
        }
        Ok(())
    }

    fn prepare_task_write(
        &self,
        project: &Project,
        notes: &BTreeMap<TaskId, PresentFileSnapshot>,
        transaction: &mut FileTransaction,
        directories: &mut Vec<DirectoryRemoval>,
        write: TaskWrite,
    ) -> Result<(), TaskMutationError<ObsidianStoreError>> {
        match write {
            TaskWrite::Patch { id, patch } => {
                let mut file = MarkdownFile::from_snapshot(note_snapshot(notes, &id)?)
                    .map_err(markdown_store_error)?;
                Self::apply_task_patch(&mut file, &patch).map_err(TaskMutationError::Store)?;
                let (current, contents) = file.into_replacement().map_err(markdown_store_error)?;
                transaction
                    .replace(FileSnapshot::Present(current), contents)
                    .map_err(file_store_error)
            }
            TaskWrite::DeleteNote { id, deletion } => {
                let source = note_snapshot(notes, &id)?;
                self.prepare_task_deletion(
                    project,
                    transaction,
                    directories,
                    &id,
                    source,
                    &deletion,
                )
            }
        }
    }

    /// Removes or trashes a task file together with its plan; its documents directory follows
    /// after the file transaction commits.
    fn prepare_task_deletion(
        &self,
        project: &Project,
        transaction: &mut FileTransaction,
        directories: &mut Vec<DirectoryRemoval>,
        id: &TaskId,
        source: PresentFileSnapshot,
        deletion: &pwf_wire::confirmation::TaskDeletion,
    ) -> Result<(), TaskMutationError<ObsidianStoreError>> {
        let configured = self
            .task_deletion(project)
            .map_err(TaskMutationError::Store)?;
        if configured != *deletion {
            return Err(TaskMutationError::Store(
                ObsidianStoreError::TaskDeletionChanged,
            ));
        }
        let attachments = task_attachments(source.path(), id);
        let plan = present_attachment(&attachments.plan)?;
        let Some(trash_folder) = deletion.trash_folder() else {
            transaction.remove(source).map_err(file_store_error)?;
            if let Some(plan) = plan {
                transaction.remove(plan).map_err(file_store_error)?;
            }
            if attachments.docs.exists {
                directories.push(DirectoryRemoval::Delete(attachments.docs.path));
            }
            return Ok(());
        };
        let destinations = task_trash_destinations(source.path(), &attachments, &trash_folder)
            .map_err(TaskMutationError::Store)?;
        transaction
            .rename(source, missing_snapshot(&destinations.task)?)
            .map_err(file_store_error)?;
        if let (Some(plan), Some(destination)) = (plan, destinations.plan) {
            transaction
                .rename(plan, missing_snapshot(&destination)?)
                .map_err(file_store_error)?;
        }
        if let Some(destination) = destinations.docs {
            directories.push(DirectoryRemoval::Move {
                from: attachments.docs.path,
                to: destination,
            });
        }
        Ok(())
    }
}

fn present_attachment(
    attachment: &TaskAttachment,
) -> Result<Option<PresentFileSnapshot>, TaskMutationError<ObsidianStoreError>> {
    if !attachment.exists {
        return Ok(None);
    }
    Ok(
        match snapshot(&attachment.path).map_err(file_store_error)? {
            FileSnapshot::Present(file) => Some(file),
            FileSnapshot::Missing(_) => None,
        },
    )
}

fn resolve_note(
    task_paths: &BTreeMap<TaskId, PathBuf>,
    expected: &ExpectedTaskRevision,
) -> Result<PresentFileSnapshot, TaskMutationError<ObsidianStoreError>> {
    let Some(path) = task_paths.get(&expected.id) else {
        return Err(stale(expected, TaskRevisionState::Missing));
    };
    let FileSnapshot::Present(current) = snapshot(path).map_err(file_store_error)? else {
        return Err(stale(expected, TaskRevisionState::Missing));
    };
    if current.revision() != &expected.revision {
        return Err(stale(
            expected,
            TaskRevisionState::Present(current.revision().clone()),
        ));
    }
    Ok(current)
}

fn note_snapshot(
    notes: &BTreeMap<TaskId, PresentFileSnapshot>,
    id: &TaskId,
) -> Result<PresentFileSnapshot, TaskMutationError<ObsidianStoreError>> {
    notes.get(id).cloned().ok_or_else(|| {
        TaskMutationError::Store(ObsidianStoreError::TaskNotFound { id: id.clone() })
    })
}

fn missing_snapshot(
    path: &Path,
) -> Result<MissingFileSnapshot, TaskMutationError<ObsidianStoreError>> {
    match snapshot(path).map_err(file_store_error)? {
        FileSnapshot::Missing(snapshot) => Ok(snapshot),
        FileSnapshot::Present(_) => Err(TaskMutationError::Store(
            ObsidianStoreError::TaskTrashDestinationExists {
                path: path.to_path_buf(),
            },
        )),
    }
}

fn stale(
    expected: &ExpectedTaskRevision,
    current: TaskRevisionState,
) -> TaskMutationError<ObsidianStoreError> {
    TaskMutationError::StaleTask {
        id: expected.id.clone(),
        expected: expected.revision.clone(),
        current,
    }
}

fn map_file_error(
    error: FileTransactionError,
    expected_by_path: &BTreeMap<PathBuf, ExpectedTaskRevision>,
) -> TaskMutationError<ObsidianStoreError> {
    match error {
        FileTransactionError::Changed { path, current, .. } => {
            if let Some(expected) = expected_by_path.get(&path) {
                let current = match current {
                    FileState::Present(revision) => TaskRevisionState::Present(revision),
                    FileState::Missing => TaskRevisionState::Missing,
                };
                return stale(expected, current);
            }
            TaskMutationError::SourceChanged
        }
        error => file_store_error(error),
    }
}

fn file_store_error(source: FileTransactionError) -> TaskMutationError<ObsidianStoreError> {
    TaskMutationError::Store(ObsidianStoreError::TaskMutationFilesystem {
        source: io::Error::other(source),
    })
}

fn markdown_store_error(
    source: crate::obsidian::MarkdownFileError,
) -> TaskMutationError<ObsidianStoreError> {
    TaskMutationError::Store(ObsidianStoreError::WriteTaskFile {
        source: source.into_io_error(),
    })
}
