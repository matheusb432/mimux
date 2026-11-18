use pwf_models::{project::Project, task::TaskId};
use pwf_wire::task::{GroupedTaskRecord, TaskRecord};

use super::group::{ReadTaskGroupingError, read_task_grouping_for_task};
use crate::{
    ports::{project_store::ProjectStore, task_groups::TaskGroupStore, task_vault::TaskVault},
    project::{get_active_project, get_project::GetProjectError},
};

#[derive(Debug, thiserror::Error)]
pub enum GetTaskRecordError {
    #[error("Task not found: {id}")]
    TaskNotFound { id: TaskId },
    #[error(transparent)]
    ReadStore(anyhow::Error),
    #[error(transparent)]
    QueryProject(anyhow::Error),
    #[error(transparent)]
    ReadGroups(#[from] ReadTaskGroupingError),
}

/// Reads the stored record with the task's group and fold choice.
#[cqrsy::query]
pub async fn execute(
    id: &TaskId,
    store: &impl TaskVault,
    project_store: &impl ProjectStore,
    groups: &impl TaskGroupStore,
) -> Result<GroupedTaskRecord, GetTaskRecordError> {
    let loaded = load(id, store, project_store).await?;
    let grouping = read_task_grouping_for_task(groups, id).await?;
    Ok(GroupedTaskRecord {
        group: grouping.group,
        fold_choice: grouping.fold_choice,
        record: loaded.record,
    })
}

pub(super) struct LoadedTaskRecord {
    pub(super) project: Project,
    pub(super) record: TaskRecord,
}

pub(super) async fn load(
    id: &TaskId,
    store: &impl TaskVault,
    project_store: &impl ProjectStore,
) -> Result<LoadedTaskRecord, GetTaskRecordError> {
    let project = match get_active_project::execute(id.project_id(), project_store).await {
        Ok(project) => project,
        Err(GetProjectError::ProjectNotFound { .. }) => {
            return Err(GetTaskRecordError::TaskNotFound { id: id.clone() });
        }
        Err(error) => return Err(GetTaskRecordError::QueryProject(anyhow::Error::new(error))),
    };
    let record = store
        .get_task_record(&project, id)
        .map_err(|error| GetTaskRecordError::ReadStore(anyhow::Error::new(error)))?
        .ok_or_else(|| GetTaskRecordError::TaskNotFound { id: id.clone() })?;
    Ok(LoadedTaskRecord { project, record })
}
