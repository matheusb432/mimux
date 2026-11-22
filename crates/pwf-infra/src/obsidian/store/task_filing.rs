//! Files each task in the folder its status names; see `crate::obsidian::task_folder`.

use std::{
    collections::BTreeSet,
    io,
    path::{Path, PathBuf},
};

use pwf_models::{
    project::Project,
    task::{TaskId, TaskStatus},
};

use super::{ObsidianStore, ObsidianStoreError, task_record::task_status};
use crate::obsidian::{
    identity::TaskRead,
    task_folder::{TaskFolderListing, TaskPlacement, file_task},
};

/// What a filing pass moved, and the tasks it could not move.
#[derive(Debug, Default)]
pub struct FiledTasks {
    /// Tasks whose file or companions moved, with where the task file is now.
    pub moved: Vec<(TaskId, PathBuf)>,
    pub failed: Vec<(TaskId, io::Error)>,
}

impl ObsidianStore {
    /// Moves every task file whose folder does not match its status, and companions left in the
    /// other folder, such as after an external edit, a synchronizer delivery, an interrupted
    /// move, or an upgrade from the flat layout. Tasks whose status cannot be read stay, and so
    /// do files that share an ID.
    ///
    /// # Errors
    ///
    /// Fails without moving anything when the task directory cannot be read.
    pub fn file_tasks_by_status(
        &self,
        project: &Project,
    ) -> Result<FiledTasks, ObsidianStoreError> {
        let directory = self.tasks_path(project)?;
        let tasks = self.map_task_files(
            project,
            TaskRead::Frontmatter,
            |id, _, file, frontmatter| {
                Ok((
                    id,
                    file.path().to_path_buf(),
                    task_status(file.path(), frontmatter).ok(),
                ))
            },
        )?;
        let task_files: BTreeSet<PathBuf> = tasks
            .tasks
            .iter()
            .map(|((_, path, _), _)| path.clone())
            .chain(tasks.duplicate_paths().cloned())
            .collect();
        let placements: Vec<_> = tasks
            .tasks
            .iter()
            .filter_map(|((id, path, status), _)| Some((id, path.as_path(), (*status)?)))
            .collect();
        self.file_changed_tasks(&directory, &task_files, &placements)
    }

    /// `task_files` lists every task file in the directory, including files that share an ID.
    pub(super) fn file_changed_tasks(
        &self,
        directory: &Path,
        task_files: &BTreeSet<PathBuf>,
        tasks: &[(&TaskId, &Path, TaskStatus)],
    ) -> Result<FiledTasks, ObsidianStoreError> {
        let mut listing = TaskFolderListing::read(directory)
            .map_err(|source| ObsidianStoreError::ReadTaskFile { source })?;
        let mut filed = FiledTasks::default();
        for &(id, file, status) in tasks {
            let placement = TaskPlacement { id, file, status };
            match file_task(directory, &mut listing, &placement, task_files) {
                Ok(Some(path)) => filed.moved.push((id.clone(), path)),
                Ok(None) => {}
                Err(error) => filed.failed.push((id.clone(), error)),
            }
        }
        if !filed.moved.is_empty() || !filed.failed.is_empty() {
            self.invalidate_task_index(directory);
        }
        Ok(filed)
    }
}
