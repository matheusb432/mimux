//! Registry state that boxes replicate: each resource carries the version of its last write, and
//! removed resources stay as versioned tombstones so that a merge never resurrects them.

use std::collections::BTreeMap;

use pwf_models::{
    change::BoxName,
    project::{
        ObsidianVault, ProjectCreatedAt, ProjectId, ProjectLanding, ProjectName, ProjectSource,
        ProjectTasks,
    },
    replication::ReplicaVersion,
    task::{FoldChoice, TaskGroupName, TaskId},
};

/// One resource's last write; `None` records its removal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Versioned<V> {
    pub version: ReplicaVersion,
    pub value: Option<V>,
}

impl<V: Ord> Versioned<V> {
    /// Reports whether this write replaces `other`: the later version wins, and identical
    /// versions, which only rows from before replication share, keep the greater value so that
    /// every box picks the same one.
    #[must_use]
    pub fn supersedes(&self, other: &Self) -> bool {
        (&self.version, &self.value) > (&other.version, &other.value)
    }
}

/// A project's identity and locations, which add, rename, and update operations write together.
/// Its pause state and snapshot setting are separate resources, so that pausing a project on one
/// box never carries that box's copy of the other fields. Paths under the home directory use the
/// `~/` form, so that boxes with different home directories resolve them locally.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct ProjectReplica {
    pub title: ProjectName,
    pub source: Option<ProjectSource>,
    pub tasks: ProjectTasks,
    pub obsidian_vault: Option<ObsidianVault>,
    pub created_at: ProjectCreatedAt,
}

/// Names one task group within its project.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct TaskGroupKey {
    pub project: ProjectId,
    pub name: TaskGroupName,
}

/// Writes `PROJECT/name`; group names never contain a slash.
impl std::fmt::Display for TaskGroupKey {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{}/{}", self.project, self.name)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct TaskGroupReplica {
    pub parent: Option<TaskGroupName>,
}

/// Every versioned replicated resource of one box.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReplicaEntries {
    pub projects: BTreeMap<ProjectId, Versioned<ProjectReplica>>,
    /// Whether each project is paused.
    pub project_pauses: BTreeMap<ProjectId, Versioned<bool>>,
    /// Whether each project's generated snapshot is enabled.
    pub project_snapshots: BTreeMap<ProjectId, Versioned<bool>>,
    /// Each project's landing. Off is recorded as absence, so a box that never changed a
    /// project's landing records no write that could replace another box's choice.
    pub project_landings: BTreeMap<ProjectId, Versioned<ProjectLanding>>,
    pub task_groups: BTreeMap<TaskGroupKey, Versioned<TaskGroupReplica>>,
    pub task_group_members: BTreeMap<TaskId, Versioned<TaskGroupName>>,
    pub task_fold_choices: BTreeMap<TaskId, Versioned<FoldChoice>>,
}

impl ReplicaEntries {
    #[must_use]
    pub fn len(&self) -> usize {
        self.projects.len()
            + self.project_pauses.len()
            + self.project_snapshots.len()
            + self.project_landings.len()
            + self.task_groups.len()
            + self.task_group_members.len()
            + self.task_fold_choices.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// The values a box's registry tables hold now, before versions are attached.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReplicaValues {
    pub projects: BTreeMap<ProjectId, ProjectReplica>,
    pub project_pauses: BTreeMap<ProjectId, bool>,
    pub project_snapshots: BTreeMap<ProjectId, bool>,
    /// Only landings that are not off.
    pub project_landings: BTreeMap<ProjectId, ProjectLanding>,
    pub task_groups: BTreeMap<TaskGroupKey, TaskGroupReplica>,
    pub task_group_members: BTreeMap<TaskId, TaskGroupName>,
    pub task_fold_choices: BTreeMap<TaskId, FoldChoice>,
}

/// The replicated state one box serves to its peers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReplicaState {
    pub box_name: BoxName,
    /// This box still waits for its first sync from its seed peer, so its legacy rows are not
    /// yet authoritative and peers ignore them.
    pub seed_pending: bool,
    pub entries: ReplicaEntries,
    /// Each project's task-ID allocation counter, which merges by maximum rather than by version.
    pub task_sequences: BTreeMap<ProjectId, u16>,
}
