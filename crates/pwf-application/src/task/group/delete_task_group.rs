use pwf_models::task::TaskGroupName;
use pwf_wire::{
    project::{GetProject, ProjectStatusFilter},
    task::group::DeleteTaskGroup,
};

use super::{ReadTaskGroupingError, read_project_grouping};
use crate::{
    ports::{
        project_store::ProjectStore,
        task_groups::{TaskGroupChange, TaskGroupStore, TaskGroupStoreError},
    },
    project::get_project::{self, GetProjectError},
};

#[derive(Debug, thiserror::Error)]
pub enum DeleteTaskGroupError {
    #[error(transparent)]
    GetProject(#[from] GetProjectError),
    #[error(transparent)]
    ReadGroups(#[from] ReadTaskGroupingError),
    #[error("unknown group {name}")]
    UnknownGroup { name: TaskGroupName },
    #[error(transparent)]
    Store(#[from] TaskGroupStoreError),
}

/// Removes one group; its members become ungrouped and its subgroups move to its parent.
#[cqrsy::command]
pub async fn execute(
    command: DeleteTaskGroup,
    project_store: &impl ProjectStore,
    groups: &impl TaskGroupStore,
) -> Result<(), DeleteTaskGroupError> {
    let project = get_project::execute(
        GetProject::new(command.project_id, ProjectStatusFilter::IncludingPaused),
        project_store,
    )
    .await?;
    let grouping = read_project_grouping(groups, &project.id).await?;
    if !grouping.groups().contains(&command.name) {
        return Err(DeleteTaskGroupError::UnknownGroup { name: command.name });
    }
    groups
        .apply_task_group_changes(
            &project.id,
            &[TaskGroupChange::Remove { name: command.name }],
        )
        .await?;
    Ok(())
}
