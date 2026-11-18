use pwf_wire::task::{
    AddTask, AddTaskBody, CloneTask, ClonedTaskProjectId, CreatedTask, TaskMutationResult,
};

use crate::{
    ports::{
        clock::Clock, project_store::ProjectStore, task_groups::TaskGroupStore,
        task_vault::TaskVault, user_settings::TaskBodyPresetReader,
    },
    task::{
        add_task::{self, AddTaskError},
        get_task::{self, GetTaskError},
        group::{self, ReadTaskGroupingError},
    },
};

#[derive(Debug, thiserror::Error)]
pub enum CloneTaskError {
    #[error(transparent)]
    GetTask(#[from] GetTaskError),
    #[error(transparent)]
    ReadGroups(#[from] ReadTaskGroupingError),
    #[error(transparent)]
    AddTask(#[from] AddTaskError),
}

/// Copies the task, its group path, and its fold choice; a clone into another project joins or
/// creates the same group path there.
#[cqrsy::command]
pub async fn execute(
    command: CloneTask,
    store: &impl TaskVault,
    project_store: &impl ProjectStore,
    groups: &impl TaskGroupStore,
    clock: &impl Clock,
    preset_reader: &impl TaskBodyPresetReader,
) -> Result<TaskMutationResult<CreatedTask>, CloneTaskError> {
    let CloneTask { id, project_id } = command;
    let project_id = match project_id {
        ClonedTaskProjectId::SameAsTask => id.project_id().to_owned(),
        ClonedTaskProjectId::Id(project_id) => project_id,
    };
    let task = get_task::execute(&id, store, project_store).await?;
    let grouping = group::read_project_grouping(groups, id.project_id()).await?;

    Ok(add_task::execute(
        AddTask {
            project_id,
            body: AddTaskBody::from_body(task.title, task.body),
            blocked_by: task.blocked_by,
            effort: task.effort,
            tags: task.tags,
            priority: task.priority,
            group: grouping.group_path_of(&id),
            fold_choice: grouping.fold_choice(&id),
        },
        store,
        project_store,
        groups,
        clock,
        preset_reader,
    )
    .await?)
}
