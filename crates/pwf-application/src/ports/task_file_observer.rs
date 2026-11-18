use std::collections::BTreeMap;

use pwf_models::{
    project::Project,
    revision::ContentRevision,
    task::{TaskId, TaskStatus},
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ObservedTaskFile {
    pub revision: ContentRevision,
    /// Absent when the file's status cannot be parsed.
    pub status: Option<TaskStatus>,
}

/// The task files currently in one project's task directory.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ObservedTaskFiles {
    pub files: BTreeMap<TaskId, ObservedTaskFile>,
    /// False when some file could not be read or identified, so an absent ID may still exist.
    pub complete: bool,
}

/// Reads the content revision and status of every task file in a project, reading current files.
pub trait TaskFileObserver: Send + Sync + 'static {
    type Error: std::error::Error + Send + Sync + 'static;

    fn observe_task_files(&self, project: &Project) -> Result<ObservedTaskFiles, Self::Error>;
}
