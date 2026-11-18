use pwf_models::{project::Project, revision::ContentRevision, task::TaskId};
use pwf_wire::task::TaskFilePath;

/// What identifies a task across its edits: the time it was created, or, for task files
/// without one, its title.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskIdentity {
    /// The stored `created_at` text.
    pub created_at: Option<String>,
    pub title: Option<String>,
}

impl TaskIdentity {
    /// Reports whether both describe one task: equal creation times when both have one, else
    /// equal titles.
    #[must_use]
    pub fn matches(&self, other: &Self) -> bool {
        match (&self.created_at, &other.created_at) {
            (Some(created), Some(other_created)) => created == other_created,
            _ => self.title == other.title,
        }
    }
}

/// The task file a conflict copy conflicted with: the one holding the copy's task ID.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConflictedTask {
    pub identity: TaskIdentity,
    /// The copy holds exactly the task file's bytes.
    pub identical: bool,
}

/// A file-synchronizer conflict copy of a task file, such as Syncthing's
/// `<ID>.sync-conflict-<date>-<time>-<device>.md`, which holds the losing side of edits that
/// two boxes made to `<ID>.md` while apart.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskConflictCopy {
    pub locator: TaskFilePath,
    /// The task ID in the copy's frontmatter.
    pub id: TaskId,
    pub revision: ContentRevision,
    pub identity: TaskIdentity,
    /// `None` when no task file holds the copy's ID any more.
    pub original: Option<ConflictedTask>,
    /// Another task file already holds this copy's content under that task's ID, as a renumbered
    /// copy does.
    pub renumbered_as: Option<TaskId>,
}

/// Where a renumbered copy and its identifiable sidecars went.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenumberedConflictCopy {
    pub task: TaskFilePath,
    /// Sidecar conflict copies from the same device, such as a plan file, moved beside the task.
    pub sidecars: Vec<TaskFilePath>,
}

/// Finds and resolves conflict copies of task files in a project's task directory.
pub trait TaskConflictCopies: Send + Sync {
    type Error: std::error::Error + Send + Sync + 'static;

    fn list_task_conflict_copies(
        &self,
        project: &Project,
    ) -> Result<Vec<TaskConflictCopy>, Self::Error>;

    /// Publishes the copy as task `id`, moves its sidecar conflict copies, and removes the copy;
    /// fails without removing it when the copy changed since it was listed.
    fn renumber_task_conflict_copy(
        &self,
        project: &Project,
        copy: &TaskConflictCopy,
        id: &TaskId,
    ) -> Result<RenumberedConflictCopy, Self::Error>;

    /// Removes a copy whose content another task file already holds; fails when the copy
    /// changed since it was listed.
    fn remove_task_conflict_copy(
        &self,
        project: &Project,
        copy: &TaskConflictCopy,
    ) -> Result<(), Self::Error>;
}
