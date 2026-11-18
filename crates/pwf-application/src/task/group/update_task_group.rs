use pwf_models::task::{TaskGroupName, TaskGroupPath};
use pwf_wire::{
    patch_field::PatchField,
    project::{GetProject, ProjectStatusFilter},
    set_field::SetField,
    task::group::UpdateTaskGroup,
};

use super::{ProjectTaskGroups, ReadTaskGroupingError, read_project_grouping};
use crate::{
    ports::{
        project_store::ProjectStore,
        task_groups::{TaskGroupChange, TaskGroupStore, TaskGroupStoreError},
    },
    project::get_project::{self, GetProjectError},
};

#[derive(Debug, thiserror::Error)]
pub enum UpdateTaskGroupError {
    #[error(transparent)]
    GetProject(#[from] GetProjectError),
    #[error(transparent)]
    ReadGroups(#[from] ReadTaskGroupingError),
    #[error("unknown group {name}")]
    UnknownGroup { name: TaskGroupName },
    #[error("unknown parent group {name}")]
    UnknownParent { name: TaskGroupName },
    #[error("group {name} already exists")]
    NameTaken { name: TaskGroupName },
    #[error("cannot move group {group} inside itself or its subgroup {parent}")]
    Cycle {
        group: TaskGroupName,
        parent: TaskGroupName,
    },
    #[error(
        "moving group {group} under {parent} would nest deeper than {} groups",
        TaskGroupPath::DEPTH_MAX
    )]
    TooDeep {
        group: TaskGroupName,
        parent: TaskGroupName,
    },
    #[error(transparent)]
    Store(#[from] TaskGroupStoreError),
}

/// Renames a group or moves it under another group of the same project.
#[cqrsy::command]
pub async fn execute(
    command: UpdateTaskGroup,
    project_store: &impl ProjectStore,
    groups: &impl TaskGroupStore,
) -> Result<(), UpdateTaskGroupError> {
    let project = get_project::execute(
        GetProject::new(
            command.project_id.clone(),
            ProjectStatusFilter::IncludingPaused,
        ),
        project_store,
    )
    .await?;
    let grouping = read_project_grouping(groups, &project.id).await?;
    let changes = plan_update(grouping.groups(), command)?;
    if !changes.is_empty() {
        groups
            .apply_task_group_changes(&project.id, &changes)
            .await?;
    }
    Ok(())
}

/// Moves first, while the group still has its current name, then renames it.
fn plan_update(
    tree: &ProjectTaskGroups,
    command: UpdateTaskGroup,
) -> Result<Vec<TaskGroupChange>, UpdateTaskGroupError> {
    let UpdateTaskGroup {
        name,
        new_name,
        parent,
        ..
    } = command;
    if !tree.contains(&name) {
        return Err(UpdateTaskGroupError::UnknownGroup { name });
    }
    let mut changes = Vec::new();
    match parent {
        PatchField::NoAction => {}
        PatchField::Clear => {
            if tree.parent(&name).is_some() {
                changes.push(TaskGroupChange::Reparent {
                    name: name.clone(),
                    parent: None,
                });
            }
        }
        PatchField::Set(parent) => {
            if !tree.contains(&parent) {
                return Err(UpdateTaskGroupError::UnknownParent { name: parent });
            }
            if tree.is_within(&parent, &name) {
                return Err(UpdateTaskGroupError::Cycle {
                    group: name,
                    parent,
                });
            }
            if tree.depth(&parent) + tree.height(&name) > TaskGroupPath::DEPTH_MAX {
                return Err(UpdateTaskGroupError::TooDeep {
                    group: name,
                    parent,
                });
            }
            if tree.parent(&name) != Some(&parent) {
                changes.push(TaskGroupChange::Reparent {
                    name: name.clone(),
                    parent: Some(parent),
                });
            }
        }
    }
    if let SetField::Set(new_name) = new_name
        && new_name != name
    {
        if tree.contains(&new_name) {
            return Err(UpdateTaskGroupError::NameTaken { name: new_name });
        }
        changes.push(TaskGroupChange::Rename { name, new_name });
    }
    Ok(changes)
}

#[cfg(test)]
mod tests {
    use pwf_models::project::ProjectId;

    use super::*;
    use crate::ports::task_groups::TaskGroupRecord;

    fn name(raw: &str) -> TaskGroupName {
        TaskGroupName::try_new(raw).unwrap()
    }

    fn tree() -> ProjectTaskGroups {
        ProjectTaskGroups::try_new(
            [
                ("release_prep", None),
                ("docs", Some("release_prep")),
                ("api", Some("docs")),
                ("other", None),
            ]
            .into_iter()
            .map(|(group, parent)| TaskGroupRecord {
                name: name(group),
                parent: parent.map(name),
            })
            .collect(),
        )
        .unwrap()
    }

    fn update(
        group: &str,
        new_name: Option<&str>,
        parent: PatchField<TaskGroupName>,
    ) -> UpdateTaskGroup {
        UpdateTaskGroup::try_new(
            ProjectId::try_new("FOO").unwrap(),
            name(group),
            new_name.map(name).into(),
            parent,
        )
        .unwrap()
    }

    #[test]
    fn moves_reject_cycles_unknown_parents_and_excess_depth() {
        let tree = tree();
        assert!(matches!(
            plan_update(
                &tree,
                update("release_prep", None, PatchField::Set(name("api")))
            ),
            Err(UpdateTaskGroupError::Cycle { .. })
        ));
        assert!(matches!(
            plan_update(&tree, update("docs", None, PatchField::Set(name("docs")))),
            Err(UpdateTaskGroupError::Cycle { .. })
        ));
        assert!(matches!(
            plan_update(
                &tree,
                update("docs", None, PatchField::Set(name("missing")))
            ),
            Err(UpdateTaskGroupError::UnknownParent { .. })
        ));
        assert!(matches!(
            plan_update(&tree, update("missing", Some("x"), PatchField::NoAction)),
            Err(UpdateTaskGroupError::UnknownGroup { .. })
        ));
        assert_eq!(
            plan_update(&tree, update("docs", None, PatchField::Set(name("other")))).unwrap(),
            [TaskGroupChange::Reparent {
                name: name("docs"),
                parent: Some(name("other")),
            }]
        );
    }

    #[test]
    fn renames_follow_moves_and_reject_taken_names() {
        let tree = tree();
        assert!(matches!(
            plan_update(&tree, update("docs", Some("other"), PatchField::NoAction)),
            Err(UpdateTaskGroupError::NameTaken { .. })
        ));
        assert_eq!(
            plan_update(&tree, update("docs", Some("guides"), PatchField::Clear)).unwrap(),
            [
                TaskGroupChange::Reparent {
                    name: name("docs"),
                    parent: None,
                },
                TaskGroupChange::Rename {
                    name: name("docs"),
                    new_name: name("guides"),
                },
            ]
        );
        assert_eq!(
            plan_update(&tree, update("other", Some("other"), PatchField::Clear)).unwrap(),
            []
        );
    }
}
