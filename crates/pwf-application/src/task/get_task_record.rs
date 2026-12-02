use pwf_models::{
    project::{InactiveProject, Project},
    task::TaskId,
};
use pwf_wire::{
    project::{GetProject, ProjectStatusFilter},
    task::{GroupedTaskRecord, TaskRecord},
};

use super::group::{ReadTaskGroupingError, read_task_grouping_for_task};
use crate::{
    ports::{project_store::ProjectStore, task_groups::TaskGroupStore, task_vault::TaskVault},
    project::{
        get_active_project,
        get_project::{self, GetProjectError},
    },
};

#[derive(Debug, thiserror::Error)]
pub enum GetTaskRecordError {
    #[error("Task not found: {id}")]
    TaskNotFound { id: TaskId },
    #[error("{id}: {project}")]
    ProjectNotActive {
        id: TaskId,
        project: InactiveProject,
    },
    #[error(transparent)]
    ReadStore(anyhow::Error),
    #[error(transparent)]
    QueryProject(anyhow::Error),
    #[error(transparent)]
    ReadGroups(#[from] ReadTaskGroupingError),
}

/// Reads the stored record with the task's group and fold choice, in a paused or unmanaged project
/// too.
#[cqrsy::query]
pub async fn execute(
    id: &TaskId,
    store: &impl TaskVault,
    project_store: &impl ProjectStore,
    groups: &impl TaskGroupStore,
) -> Result<GroupedTaskRecord, GetTaskRecordError> {
    let loaded = load(
        id,
        store,
        project_store,
        ProjectStatusFilter::IncludingPaused,
    )
    .await?;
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

/// Reads the task from a project `eligible` admits: reads take every project, while writes take
/// only active ones and name a paused or unmanaged project's status.
pub(super) async fn load(
    id: &TaskId,
    store: &impl TaskVault,
    project_store: &impl ProjectStore,
    eligible: ProjectStatusFilter,
) -> Result<LoadedTaskRecord, GetTaskRecordError> {
    let found = match eligible {
        ProjectStatusFilter::ActiveOnly => {
            get_active_project::execute(id.project_id(), project_store).await
        }
        ProjectStatusFilter::IncludingPaused => {
            get_project::execute(GetProject::new(id.project_id(), eligible), project_store).await
        }
    };
    let project = match found {
        Ok(project) => project,
        Err(GetProjectError::ProjectNotFound { .. }) => {
            return Err(GetTaskRecordError::TaskNotFound { id: id.clone() });
        }
        Err(GetProjectError::ProjectNotActive(project)) => {
            return Err(GetTaskRecordError::ProjectNotActive {
                id: id.clone(),
                project,
            });
        }
        Err(error @ GetProjectError::Unexpected { .. }) => {
            return Err(GetTaskRecordError::QueryProject(anyhow::Error::new(error)));
        }
    };
    let record = store
        .get_task_record(&project, id)
        .map_err(|error| GetTaskRecordError::ReadStore(anyhow::Error::new(error)))?
        .ok_or_else(|| GetTaskRecordError::TaskNotFound { id: id.clone() })?;
    Ok(LoadedTaskRecord { project, record })
}
