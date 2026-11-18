use std::collections::{BTreeMap, BTreeSet, HashMap};

use pwf_models::{
    project::{Project, ProjectId},
    task::{BlockedBy, TaskId},
};
use pwf_wire::{
    project::{GetProject, ProjectStatusFilter},
    task::{BlockedByResolution, BlockedByStatus, StoredBlockedBy},
};

use crate::{
    ports::{
        project_store::ProjectStore,
        task_vault::{TaskDependencyRecord, TaskGraphSnapshot, TaskVault},
    },
    project::{get_project, get_projects},
};

#[derive(Debug, thiserror::Error)]
pub(in crate::task) enum BlockedByValidationError {
    #[error("Unknown --blocked-by id(s): {}.", format_task_ids(ids))]
    UnknownIds { ids: Vec<TaskId> },
    #[error("task {target} cannot be blocked by itself ({blocker})")]
    SelfDependency { target: TaskId, blocker: TaskId },
    #[error("blocked_by cycle: {}", format_task_ids_path(path))]
    Cycle { path: Vec<TaskId> },
    #[error("task {task} at {path} has malformed blocked_by metadata {raw:?}: {reason}")]
    MalformedMetadata {
        task: TaskId,
        path: Box<pwf_wire::task::TaskFilePath>,
        raw: Box<str>,
        reason: Box<str>,
    },
}

pub(in crate::task) fn format_task_ids(ids: &[TaskId]) -> String {
    join_task_ids(ids, ", ")
}

pub(in crate::task) fn format_task_ids_path(ids: &[TaskId]) -> String {
    join_task_ids(ids, " -> ")
}

fn join_task_ids(ids: &[TaskId], separator: &str) -> String {
    ids.iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(separator)
}

pub(in crate::task) fn validate(
    target: &TaskId,
    final_blockers: &BlockedBy,
    supplied: &BlockedBy,
    dependencies: &HashMap<TaskId, TaskDependencyRecord>,
) -> Result<(), BlockedByValidationError> {
    if final_blockers.iter().any(|blocker| blocker == target) {
        return Err(BlockedByValidationError::SelfDependency {
            target: target.clone(),
            blocker: target.clone(),
        });
    }
    let unknown = supplied
        .iter()
        .filter(|id| !dependencies.contains_key(*id))
        .cloned()
        .collect::<Vec<_>>();
    if !unknown.is_empty() {
        return Err(BlockedByValidationError::UnknownIds { ids: unknown });
    }
    let mut complete = std::collections::HashSet::new();
    let mut path = vec![target];
    let mut pending = final_blockers
        .iter()
        .map(|id| (id, false))
        .collect::<Vec<_>>();
    pending.reverse();
    while let Some((id, leaving)) = pending.pop() {
        if leaving {
            path.pop();
            complete.insert(id);
            continue;
        }
        if let Some(start) = path.iter().position(|candidate| *candidate == id) {
            let mut cycle = path[start..]
                .iter()
                .map(|id| (*id).clone())
                .collect::<Vec<_>>();
            cycle.push(id.clone());
            return Err(BlockedByValidationError::Cycle { path: cycle });
        }
        if complete.contains(id) {
            continue;
        }
        let Some(record) = dependencies.get(id) else {
            continue;
        };
        match &record.blocked_by {
            StoredBlockedBy::Absent => {
                complete.insert(id);
            }
            StoredBlockedBy::Valid(blockers) => {
                path.push(id);
                pending.push((id, true));
                let start = pending.len();
                pending.extend(blockers.iter().map(|id| (id, false)));
                pending[start..].reverse();
            }
            StoredBlockedBy::Malformed { raw, reason } => {
                return Err(BlockedByValidationError::MalformedMetadata {
                    task: id.clone(),
                    path: Box::new(record.locator.clone()),
                    raw: raw.clone().into_boxed_str(),
                    reason: reason.clone().into_boxed_str(),
                });
            }
        }
    }
    Ok(())
}

#[derive(Debug, thiserror::Error)]
#[error("task read failed: {0}")]
pub(in crate::task) struct ReadBlockerGraphError(#[source] pub(in crate::task) anyhow::Error);

/// Graph metadata of the listed tasks' projects and of the projects their blockers reference.
pub(in crate::task) struct BlockerGraph<Snapshot> {
    snapshots: BTreeMap<ProjectId, Snapshot>,
}

impl<Snapshot: TaskGraphSnapshot> BlockerGraph<Snapshot> {
    /// Reads each scanned project that lists a task, then each other project a blocker names.
    /// Unreadable or unregistered referenced projects leave their blockers unknown, which never
    /// blocks.
    pub(in crate::task) async fn read<'a, Store: TaskVault<GraphSnapshot = Snapshot>>(
        listed: impl Iterator<Item = &'a TaskId>,
        scanned: &[Project],
        store: &Store,
        project_store: &impl ProjectStore,
    ) -> Result<Self, ReadBlockerGraphError> {
        let listed: Vec<&TaskId> = listed.collect();
        let listed_projects: BTreeSet<&ProjectId> =
            listed.iter().map(|task| task.project_id()).collect();
        let mut snapshots = BTreeMap::new();
        for project in scanned
            .iter()
            .filter(|project| listed_projects.contains(&project.id))
        {
            let snapshot = store
                .list_task_graph_records(project)
                .map_err(|error| ReadBlockerGraphError(anyhow::Error::new(error)))?;
            snapshots.insert(project.id.clone(), snapshot);
        }
        let mut referenced = BTreeSet::new();
        for task in listed {
            let Some(Ok(record)) = snapshots
                .get(task.project_id())
                .and_then(|snapshot: &Snapshot| snapshot.get(task))
            else {
                continue;
            };
            if let StoredBlockedBy::Valid(blockers) = &record.blocked_by {
                referenced.extend(
                    blockers
                        .iter()
                        .map(TaskId::project_id)
                        .filter(|project| !snapshots.contains_key(*project))
                        .cloned(),
                );
            }
        }
        for project in referenced_projects(&referenced, project_store).await {
            if let Ok(snapshot) = store.list_task_graph_records(&project) {
                snapshots.insert(project.id, snapshot);
            }
        }
        Ok(Self { snapshots })
    }

    /// The task's existing blockers that are active, backlogged, or cancelled, in order.
    pub(in crate::task) fn unresolved_blockers(&self, id: &TaskId) -> Vec<TaskId> {
        let Some(Ok(record)) = self
            .snapshots
            .get(id.project_id())
            .and_then(|snapshot| snapshot.get(id))
        else {
            return Vec::new();
        };
        let StoredBlockedBy::Valid(blockers) = &record.blocked_by else {
            return Vec::new();
        };
        blockers
            .iter()
            .filter(|blocker| {
                matches!(
                    self.snapshots
                        .get(blocker.project_id())
                        .and_then(|snapshot| snapshot.get(blocker)),
                    Some(Ok(record)) if blocks(record.status)
                )
            })
            .cloned()
            .collect()
    }
}

/// Reads referenced projects in one batch, or one at a time skipping unreadable rows when the
/// batch fails.
async fn referenced_projects(
    ids: &BTreeSet<ProjectId>,
    project_store: &impl ProjectStore,
) -> Vec<Project> {
    if ids.is_empty() {
        return Vec::new();
    }
    match get_projects::execute(ids, project_store).await {
        Ok(projects) => projects,
        Err(_) => readable_projects(ids, project_store).await,
    }
}

async fn readable_projects(
    ids: &BTreeSet<ProjectId>,
    project_store: &impl ProjectStore,
) -> Vec<Project> {
    let mut projects = Vec::new();
    for id in ids {
        if let Ok(project) = get_project::execute(
            GetProject::new(id.clone(), ProjectStatusFilter::IncludingPaused),
            project_store,
        )
        .await
        {
            projects.push(project);
        }
    }
    projects
}

/// Whether a blocker in this status still blocks its dependents; done blockers are lineage.
pub(in crate::task) fn blocks(status: pwf_models::task::TaskStatus) -> bool {
    status != pwf_models::task::TaskStatus::Done
}

pub(in crate::task) fn statuses(
    blocked_by: &BlockedBy,
    store: &impl TaskVault,
    primary_project: Option<&Project>,
    projects: &[Project],
) -> Vec<BlockedByStatus> {
    blocked_by
        .iter()
        .map(|id| status(store, primary_project, projects, id))
        .collect()
}

fn status(
    store: &impl TaskVault,
    primary_project: Option<&Project>,
    projects: &[Project],
    id: &TaskId,
) -> BlockedByStatus {
    let missing = || BlockedByStatus {
        id: id.clone(),
        title: None,
        resolution: BlockedByResolution::Missing,
    };
    let Some(project) = find_project(primary_project, projects, id.project_id()) else {
        return missing();
    };
    let task = match store.get_task_record(project, id) {
        Ok(task) => task,
        Err(source) => {
            return BlockedByStatus {
                id: id.clone(),
                title: None,
                resolution: BlockedByResolution::Unavailable {
                    reason: source.to_string(),
                },
            };
        }
    };
    let Some(task) = task else {
        return missing();
    };
    BlockedByStatus {
        id: id.clone(),
        title: (!task.title.trim().is_empty()).then_some(task.title),
        resolution: BlockedByResolution::Found(task.status),
    }
}

fn find_project<'project>(
    primary_project: Option<&'project Project>,
    projects: &'project [Project],
    id: &ProjectId,
) -> Option<&'project Project> {
    primary_project
        .filter(|project| &project.id == id)
        .or_else(|| projects.iter().find(|project| &project.id == id))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{blocked_by, stored_blocked_by};

    fn dependencies(edges: &[(&str, &[&str])]) -> HashMap<TaskId, TaskDependencyRecord> {
        edges
            .iter()
            .map(|(id, blockers)| {
                (
                    id.parse().unwrap(),
                    TaskDependencyRecord {
                        blocked_by: if blockers.is_empty() {
                            StoredBlockedBy::Absent
                        } else {
                            stored_blocked_by(blockers)
                        },
                        locator: pwf_wire::task::TaskFilePath::new(
                            format!("/tasks/{id}.md").into(),
                        ),
                    },
                )
            })
            .collect()
    }

    #[test]
    fn validator_preserves_unknown_and_self_dependency_diagnostics() {
        let target = "FOO-0002".parse().unwrap();
        let blockers = blocked_by(&["FOO-9999"]);
        let error = validate(&target, &blockers, &blockers, &HashMap::new()).unwrap_err();
        assert_eq!(error.to_string(), "Unknown --blocked-by id(s): FOO-9999.");
        let blockers = blocked_by(&["FOO-0002"]);
        assert!(matches!(
            validate(&target, &blockers, &blockers, &HashMap::new()),
            Err(BlockedByValidationError::SelfDependency { .. })
        ));
    }

    #[test]
    fn validator_reports_existing_and_proposed_cycles() {
        let target = "FOO-0003".parse().unwrap();
        let blockers = blocked_by(&["FOO-0001"]);
        for (last, expected) in [
            (
                "FOO-0001",
                "blocked_by cycle: FOO-0001 -> FOO-0002 -> FOO-0001",
            ),
            (
                "FOO-0003",
                "blocked_by cycle: FOO-0003 -> FOO-0001 -> FOO-0002 -> FOO-0003",
            ),
        ] {
            let graph = dependencies(&[("FOO-0001", &["FOO-0002"]), ("FOO-0002", &[last])]);
            assert_eq!(
                validate(&target, &blockers, &blockers, &graph)
                    .unwrap_err()
                    .to_string(),
                expected
            );
        }
    }

    #[test]
    fn validator_accepts_shared_descendants_and_missing_stored_descendants() {
        let target = "FOO-0005".parse().unwrap();
        let blockers = blocked_by(&["FOO-0001", "FOO-0002"]);
        let graph = dependencies(&[("FOO-0001", &["FOO-0003"]), ("FOO-0002", &["FOO-0003"])]);
        validate(&target, &blockers, &blockers, &graph).unwrap();
    }

    #[test]
    fn validator_rejects_reachable_malformed_metadata() {
        let target = "FOO-0002".parse().unwrap();
        let blockers = blocked_by(&["FOO-0001"]);
        let mut graph = dependencies(&[("FOO-0001", &[])]);
        graph
            .get_mut(&"FOO-0001".parse().unwrap())
            .unwrap()
            .blocked_by = StoredBlockedBy::Malformed {
            raw: "broken".to_string(),
            reason: "invalid metadata".to_string(),
        };
        assert!(matches!(
            validate(&target, &blockers, &blockers, &graph),
            Err(BlockedByValidationError::MalformedMetadata { .. })
        ));
    }
}
