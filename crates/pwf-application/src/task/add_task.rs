use pwf_models::{
    project::ProjectId,
    task::{FoldChoice, TaskGroupPath, TaskId, TaskTimestampError},
};
use pwf_wire::task::{AddTask, AddTaskBody, CreatedTask, TaskMutationResult, TaskMutationSummary};

use super::{
    TaskBodyTitleError,
    blocked_by::{self, BlockedByValidationError},
    group::{self, ReadTaskGroupingError, ResolveTaskGroupError, TaskGroupAssignment},
    read_task_dependencies::{self, ReadTaskDependencies, ReadTaskDependenciesError},
    render_creation_shorthand, reserve_task_id,
};
use crate::{
    ports::{
        clock::Clock,
        project_store::ProjectStore,
        task_groups::{TaskGroupChange, TaskGroupStore, TaskGroupStoreError},
        task_vault::{NewTask, TaskBodyWrite, TaskInsertion, TaskVault},
        user_settings::{TaskBodyPresetReader, UserSettingsLoadError},
    },
    project::{get_active_project, get_project::GetProjectError},
};

#[derive(Debug, thiserror::Error)]
pub enum AddTaskError {
    #[error(transparent)]
    GetProject(#[from] GetProjectError),
    #[error(transparent)]
    QueryProject(anyhow::Error),
    #[error("cannot determine the next task ID for {project}: {source}")]
    AllocateTaskId {
        project: pwf_models::project::ProjectName,
        #[source]
        source: anyhow::Error,
    },
    #[error("Unknown --blocked-by id(s): {}.", blocked_by::format_task_ids(ids))]
    UnknownBlockedByIds { ids: Vec<TaskId> },
    #[error("cannot validate --blocked-by task {id}: {source}")]
    ReadBlockedBy {
        id: TaskId,
        #[source]
        source: anyhow::Error,
    },
    #[error("task {target} cannot be blocked by itself ({blocker})")]
    SelfBlockedBy { target: TaskId, blocker: TaskId },
    #[error("blocked_by cycle: {}", blocked_by::format_task_ids_path(path))]
    BlockedByCycle { path: Vec<TaskId> },
    #[error("task {task} at {path} has malformed blocked_by metadata {raw:?}: {reason}")]
    MalformedBlockedBy {
        task: TaskId,
        path: Box<pwf_wire::task::TaskFilePath>,
        raw: Box<str>,
        reason: Box<str>,
    },
    #[error(transparent)]
    InvalidTitle(#[from] TaskBodyTitleError),
    #[error(transparent)]
    TaskBodyPresets(#[from] UserSettingsLoadError),
    #[error("cannot read the task creation time: {0}")]
    Clock(#[from] TaskTimestampError),
    #[error(transparent)]
    WriteStore(anyhow::Error),
    #[error(transparent)]
    ReadGroups(#[from] ReadTaskGroupingError),
    #[error("cannot assign group {path}: {source}")]
    Group {
        path: TaskGroupPath,
        #[source]
        source: ResolveTaskGroupError,
    },
    #[error("created task {id}, but saving its group and fold choice failed: {source}")]
    SaveGrouping {
        id: TaskId,
        #[source]
        source: TaskGroupStoreError,
    },
}

#[cqrsy::command]
pub async fn execute(
    command: AddTask,
    store: &impl TaskVault,
    project_store: &impl ProjectStore,
    groups: &impl TaskGroupStore,
    clock: &impl Clock,
    preset_reader: &impl TaskBodyPresetReader,
) -> Result<TaskMutationResult<CreatedTask>, AddTaskError> {
    let AddTask {
        project_id,
        body,
        blocked_by,
        effort,
        priority,
        tags,
        group,
        fold_choice,
    } = command;
    let project = get_active_project::execute(&project_id, project_store).await?;
    let assignment = plan_group(groups, &project.id, group.as_ref()).await?;
    let (title, body) = match body {
        AddTaskBody::Body { title, body } => (title, TaskBodyWrite::Verbatim(body)),
        AddTaskBody::Shorthand(shorthand) => {
            let presets = preset_reader.load_task_body_presets()?;
            let (title, body) =
                render_creation_shorthand(&shorthand, presets.for_project(&project.id))?;
            (title, TaskBodyWrite::Rendered(body))
        }
    };
    let id = reserve_task_id::execute(&project, store, project_store)
        .await
        .map_err(|source| AddTaskError::AllocateTaskId {
            project: project.title.clone(),
            source,
        })?;

    if let Some(blockers) = blocked_by.as_ref() {
        let dependencies = read_task_dependencies::execute(
            ReadTaskDependencies {
                target: &id,
                blockers,
            },
            store,
            project_store,
        )
        .await
        .map_err(|error| match error {
            ReadTaskDependenciesError::ReadStore { id, source } => {
                AddTaskError::ReadBlockedBy { id, source }
            }
            ReadTaskDependenciesError::QueryProject(source) => AddTaskError::QueryProject(source),
        })?;
        blocked_by::validate(&id, blockers, blockers, &dependencies)
            .map_err(map_blocked_by_error)?;
    }
    let summary = TaskMutationSummary {
        id: id.clone(),
        title: title.to_string(),
        status: pwf_models::task::TaskStatus::Active,
    };
    store
        .insert_task(TaskInsertion::new(
            &project,
            &id,
            NewTask {
                body,
                title,
                created_at: clock.now()?,
                blocked_by,
                effort,
                priority,
                tags,
            },
        ))
        .map_err(|source| AddTaskError::WriteStore(anyhow::Error::new(source)))?;
    let created_groups = save_grouping(groups, &project.id, &id, assignment, fold_choice).await?;
    Ok(TaskMutationResult {
        outcome: CreatedTask { id, created_groups },
        task: Some(summary),
    })
}

/// Resolves the requested group before the task file exists, so a bad path writes nothing.
async fn plan_group(
    groups: &impl TaskGroupStore,
    project_id: &ProjectId,
    path: Option<&TaskGroupPath>,
) -> Result<Option<TaskGroupAssignment>, AddTaskError> {
    let Some(path) = path else {
        return Ok(None);
    };
    group::read_project_grouping(groups, project_id)
        .await?
        .groups()
        .plan_assignment(path)
        .map(Some)
        .map_err(|source| AddTaskError::Group {
            path: path.clone(),
            source,
        })
}

/// Stores the new task's group and fold choice, returning the groups this created.
async fn save_grouping(
    groups: &impl TaskGroupStore,
    project_id: &ProjectId,
    id: &TaskId,
    assignment: Option<TaskGroupAssignment>,
    fold_choice: Option<FoldChoice>,
) -> Result<Vec<TaskGroupPath>, AddTaskError> {
    let mut changes = Vec::new();
    let mut created_groups = Vec::new();
    if let Some(assignment) = assignment {
        changes.extend(assignment.changes);
        changes.push(TaskGroupChange::Assign {
            task: id.clone(),
            group: Some(assignment.group),
        });
        created_groups = assignment.created;
    }
    if let Some(choice) = fold_choice {
        changes.push(TaskGroupChange::ChooseFold {
            task: id.clone(),
            choice: Some(choice),
        });
    }
    if !changes.is_empty() {
        groups
            .apply_task_group_changes(project_id, &changes)
            .await
            .map_err(|source| AddTaskError::SaveGrouping {
                id: id.clone(),
                source,
            })?;
    }
    Ok(created_groups)
}

fn map_blocked_by_error(error: BlockedByValidationError) -> AddTaskError {
    match error {
        BlockedByValidationError::UnknownIds { ids } => AddTaskError::UnknownBlockedByIds { ids },
        BlockedByValidationError::SelfDependency { target, blocker } => {
            AddTaskError::SelfBlockedBy { target, blocker }
        }
        BlockedByValidationError::Cycle { path } => AddTaskError::BlockedByCycle { path },
        BlockedByValidationError::MalformedMetadata {
            task,
            path,
            raw,
            reason,
        } => AddTaskError::MalformedBlockedBy {
            task,
            path,
            raw,
            reason,
        },
    }
}
