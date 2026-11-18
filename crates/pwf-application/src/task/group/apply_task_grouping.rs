use std::collections::{HashMap, HashSet};

use pwf_models::task::{TaskGroupName, TaskGroupPath, TaskId};
use pwf_wire::{
    project::{GetProject, ProjectStatusFilter},
    task::group::{AcceptedGroup, ApplyTaskGrouping},
};

use super::{ProjectTaskGrouping, ReadTaskGroupingError, read_project_grouping};
use crate::{
    ports::{
        project_store::ProjectStore,
        task_groups::{TaskGroupChange, TaskGroupStore, TaskGroupStoreError},
        task_vault::TaskVault,
    },
    project::get_project::{self, GetProjectError},
};

#[derive(Debug, thiserror::Error)]
pub enum ApplyTaskGroupingError {
    #[error(transparent)]
    GetProject(#[from] GetProjectError),
    #[error(transparent)]
    ReadGroups(#[from] ReadTaskGroupingError),
    #[error("task read failed: {0}")]
    ReadStore(#[source] anyhow::Error),
    #[error("{reason}")]
    Invalid { reason: String },
    #[error("proposals are stale; propose again: {}", reasons.join("; "))]
    Stale { reasons: Vec<String> },
    #[error(transparent)]
    Store(#[from] TaskGroupStoreError),
}

/// Applies accepted proposals in one transaction after checking that every task is still open,
/// ungrouped, and, for fold choices, unclassified.
#[cqrsy::command]
pub async fn execute(
    command: ApplyTaskGrouping,
    store: &impl TaskVault,
    project_store: &impl ProjectStore,
    groups: &impl TaskGroupStore,
) -> Result<(), ApplyTaskGroupingError> {
    let project = get_project::execute(
        GetProject::new(
            command.project_id.clone(),
            ProjectStatusFilter::IncludingPaused,
        ),
        project_store,
    )
    .await?;
    let grouping = read_project_grouping(groups, &project.id).await?;
    let open: HashSet<TaskId> = store
        .list_task_summaries(&project)
        .map_err(|error| ApplyTaskGroupingError::ReadStore(anyhow::Error::new(error)))?
        .into_iter()
        .filter(|summary| !summary.status.is_closed())
        .map(|summary| summary.id)
        .collect();
    let changes = plan(command, &grouping, &open)?;
    if !changes.is_empty() {
        groups
            .apply_task_group_changes(&project.id, &changes)
            .await?;
    }
    Ok(())
}

fn plan(
    command: ApplyTaskGrouping,
    grouping: &ProjectTaskGrouping,
    open: &HashSet<TaskId>,
) -> Result<Vec<TaskGroupChange>, ApplyTaskGroupingError> {
    let ApplyTaskGrouping {
        project_id,
        folds,
        groups,
    } = command;
    let invalid = |reason: String| ApplyTaskGroupingError::Invalid { reason };
    let mut stale = Vec::new();
    let check_task = |task: &TaskId, stale: &mut Vec<String>| {
        if task.project_id() != &project_id {
            return Err(invalid(format!(
                "task {task} is not in project {project_id}"
            )));
        }
        if !open.contains(task) {
            stale.push(format!("task {task} is missing or closed"));
        } else if let Some(path) = grouping.group_path_of(task) {
            stale.push(format!("task {task} is now in group {path}"));
        }
        Ok(())
    };

    let mut changes = Vec::new();
    let mut classified = HashSet::new();
    for fold in &folds {
        check_task(&fold.task_id, &mut stale)?;
        if !classified.insert(&fold.task_id) {
            return Err(invalid(format!(
                "task {} has more than one fold choice",
                fold.task_id
            )));
        }
        if let Some(choice) = grouping.fold_choice(&fold.task_id) {
            stale.push(format!("task {} is already {choice}", fold.task_id));
        }
    }
    let mut members = HashSet::new();
    for group in &groups {
        for member in &group.members {
            check_task(member, &mut stale)?;
            if !members.insert(member) {
                return Err(invalid(format!("task {member} is in more than one group")));
            }
        }
    }
    if !stale.is_empty() {
        return Err(ApplyTaskGroupingError::Stale { reasons: stale });
    }

    changes.extend(creations(&groups, grouping)?);
    for group in groups {
        for member in group.members {
            changes.push(TaskGroupChange::Assign {
                task: member,
                group: Some(group.name.clone()),
            });
        }
    }
    for fold in folds {
        changes.push(TaskGroupChange::ChooseFold {
            task: fold.task_id,
            choice: Some(fold.choice),
        });
    }
    Ok(changes)
}

/// Creates missing groups parents first; a parent may itself be an accepted new group.
fn creations(
    groups: &[AcceptedGroup],
    grouping: &ProjectTaskGrouping,
) -> Result<Vec<TaskGroupChange>, ApplyTaskGroupingError> {
    let tree = grouping.groups();
    let invalid = |reason: String| ApplyTaskGroupingError::Invalid { reason };
    let mut pending: Vec<&AcceptedGroup> = Vec::new();
    let mut names = HashSet::new();
    for group in groups {
        if !names.insert(&group.name) {
            return Err(invalid(format!("group {} is accepted twice", group.name)));
        }
        if !tree.contains(&group.name) {
            pending.push(group);
        }
    }
    let mut depths: HashMap<&TaskGroupName, usize> = HashMap::new();
    let mut changes = Vec::new();
    while !pending.is_empty() {
        let before = pending.len();
        let mut waiting = Vec::new();
        for group in pending {
            let parent_depth = match &group.parent {
                None => Some(0),
                Some(parent) if tree.contains(parent) => Some(tree.depth(parent)),
                Some(parent) => depths.get(parent).copied(),
            };
            let Some(parent_depth) = parent_depth else {
                waiting.push(group);
                continue;
            };
            if parent_depth >= TaskGroupPath::DEPTH_MAX {
                return Err(invalid(format!(
                    "group {} would nest deeper than {} groups",
                    group.name,
                    TaskGroupPath::DEPTH_MAX
                )));
            }
            depths.insert(&group.name, parent_depth + 1);
            changes.push(TaskGroupChange::Create {
                name: group.name.clone(),
                parent: group.parent.clone(),
            });
        }
        if waiting.len() == before {
            let names: Vec<String> = waiting.iter().map(|group| group.name.to_string()).collect();
            return Err(invalid(format!(
                "groups {} name unknown or circular parents",
                names.join(", ")
            )));
        }
        pending = waiting;
    }
    Ok(changes)
}

#[cfg(test)]
mod tests {
    use pwf_models::{project::ProjectId, task::FoldChoice};
    use pwf_wire::task::group::AcceptedFold;

    use super::*;
    use crate::ports::task_groups::{ProjectGroupingRecords, TaskGroupRecord};

    fn id(raw: &str) -> TaskId {
        TaskId::try_new(raw).unwrap()
    }

    fn name(raw: &str) -> TaskGroupName {
        TaskGroupName::try_new(raw).unwrap()
    }

    fn grouping() -> ProjectTaskGrouping {
        ProjectTaskGrouping::try_new(ProjectGroupingRecords {
            groups: vec![TaskGroupRecord {
                name: name("release_prep"),
                parent: None,
            }],
            members: vec![(id("FOO-0004"), name("release_prep"))],
            fold_choices: vec![(id("FOO-0005"), FoldChoice::Followup)],
        })
        .unwrap()
    }

    fn open() -> HashSet<TaskId> {
        ["FOO-0001", "FOO-0002", "FOO-0003", "FOO-0004", "FOO-0005"]
            .into_iter()
            .map(id)
            .collect()
    }

    fn accepted(name_raw: &str, parent: Option<&str>, members: &[&str]) -> AcceptedGroup {
        AcceptedGroup {
            name: name(name_raw),
            parent: parent.map(name),
            members: members.iter().map(|member| id(member)).collect(),
        }
    }

    fn command(folds: &[(&str, FoldChoice)], groups: Vec<AcceptedGroup>) -> ApplyTaskGrouping {
        ApplyTaskGrouping {
            project_id: ProjectId::try_new("FOO").unwrap(),
            folds: folds
                .iter()
                .map(|(task, choice)| AcceptedFold {
                    task_id: id(task),
                    choice: *choice,
                })
                .collect(),
            groups,
        }
    }

    #[test]
    fn accepted_groups_create_parents_first_then_assign_and_classify() {
        let changes = plan(
            command(
                &[("FOO-0003", FoldChoice::Independent)],
                vec![
                    accepted("api", Some("docs"), &["FOO-0001"]),
                    accepted("docs", Some("release_prep"), &[]),
                    accepted("release_prep", None, &["FOO-0002"]),
                ],
            ),
            &grouping(),
            &open(),
        )
        .unwrap();
        assert_eq!(
            changes,
            [
                TaskGroupChange::Create {
                    name: name("docs"),
                    parent: Some(name("release_prep")),
                },
                TaskGroupChange::Create {
                    name: name("api"),
                    parent: Some(name("docs")),
                },
                TaskGroupChange::Assign {
                    task: id("FOO-0001"),
                    group: Some(name("api")),
                },
                TaskGroupChange::Assign {
                    task: id("FOO-0002"),
                    group: Some(name("release_prep")),
                },
                TaskGroupChange::ChooseFold {
                    task: id("FOO-0003"),
                    choice: Some(FoldChoice::Independent),
                },
            ]
        );
    }

    #[test]
    fn stale_tasks_reject_the_whole_application() {
        let error = plan(
            command(
                &[("FOO-0005", FoldChoice::Independent)],
                vec![accepted("docs", None, &["FOO-0004", "FOO-0009"])],
            ),
            &grouping(),
            &open(),
        )
        .unwrap_err();
        assert!(
            matches!(error, ApplyTaskGroupingError::Stale { .. }),
            "{error:?}"
        );
        let ApplyTaskGroupingError::Stale { reasons } = error else {
            return;
        };
        assert_eq!(
            reasons,
            [
                "task FOO-0005 is already followup",
                "task FOO-0004 is now in group release_prep",
                "task FOO-0009 is missing or closed",
            ]
        );
    }

    #[test]
    fn conflicting_or_circular_acceptances_are_invalid() {
        for groups in [
            vec![
                accepted("docs", None, &["FOO-0001"]),
                accepted("api", None, &["FOO-0001"]),
            ],
            vec![
                accepted("docs", Some("api"), &["FOO-0001"]),
                accepted("api", Some("docs"), &["FOO-0002"]),
            ],
            vec![accepted("docs", Some("missing"), &["FOO-0001"])],
            vec![
                accepted("docs", None, &["FOO-0001"]),
                accepted("docs", None, &["FOO-0002"]),
            ],
        ] {
            assert!(matches!(
                plan(command(&[], groups), &grouping(), &open()),
                Err(ApplyTaskGroupingError::Invalid { .. })
            ));
        }
        assert!(matches!(
            plan(
                command(&[], vec![accepted("docs", None, &["BAR-0001"])]),
                &grouping(),
                &open()
            ),
            Err(ApplyTaskGroupingError::Invalid { .. })
        ));
    }
}
