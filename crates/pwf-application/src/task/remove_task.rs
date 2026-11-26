use pwf_models::{
    project::Project,
    task::{TaskId, TaskTitle, TaskTitleError},
};
use pwf_wire::{
    confirmation::RemoveTaskConfirmation,
    project::ProjectStatusFilter,
    task::{
        DeleteTask, DeleteTaskOutcome, StoredBlockedBy, TaskFilePath, TaskMutationResult,
        TaskMutationSummary,
    },
};

use super::{
    blocked_by, commit_task_writes,
    resolve_task_project::{self, ResolveTaskProjectError},
};
use crate::{
    ports::{
        confirmation::{ConfirmationClient, ConfirmationClientError},
        project_store::ProjectStore,
        task_vault::{
            ExpectedTaskRevision, TaskDependencyRecord, TaskMutationError, TaskVault, TaskWrite,
        },
    },
    project::list_projects,
};

#[derive(Debug, thiserror::Error)]
pub enum RemoveTaskError {
    #[error("project deletion configuration changed after confirmation; retry removal")]
    DeletionChanged,
    #[error("Task not found: {id}")]
    TaskNotFound { id: TaskId },
    #[error(transparent)]
    ResolveProject(#[from] ResolveTaskProjectError),
    #[error(transparent)]
    Confirmation(#[from] ConfirmationClientError),
    #[error(transparent)]
    Revision(#[from] super::TaskRevisionConflict),
    #[error("task {id} has an invalid persisted title: {source}")]
    InvalidTitle {
        id: TaskId,
        #[source]
        source: TaskTitleError,
    },
    #[error(
        "cannot remove task {target}; dependent task(s): {}",
        blocked_by::format_task_ids(dependents)
    )]
    HasDependents {
        target: TaskId,
        dependents: Vec<TaskId>,
    },
    #[error("task {task} at {path} has malformed blocked_by metadata {raw:?}: {reason}")]
    MalformedBlockedBy {
        task: TaskId,
        path: Box<TaskFilePath>,
        raw: Box<str>,
        reason: Box<str>,
    },
    #[error("cannot inspect task dependents: {0}")]
    ReadDependents(#[source] anyhow::Error),
    #[error(transparent)]
    WriteStore(anyhow::Error),
    #[error(transparent)]
    Mutation(#[from] TaskMutationError<anyhow::Error>),
}

/// Confirms the deletion destination before removing the task file.
#[cqrsy::command]
pub async fn execute(
    command: &DeleteTask,
    store: &impl TaskVault,
    project_store: &impl ProjectStore,
    confirmation_client: &mut dyn ConfirmationClient<Confirmation = RemoveTaskConfirmation>,
) -> Result<TaskMutationResult<DeleteTaskOutcome>, RemoveTaskError> {
    let prepared = prepare_removal(&command.id, store, project_store).await?;
    if !confirmation_client
        .confirm(prepared.confirmation.clone())
        .await?
    {
        return Ok(TaskMutationResult {
            outcome: DeleteTaskOutcome::Aborted,
            task: None,
        });
    }
    confirmation_client.lock_task_writers().await?;
    validate_removal(&prepared, store, project_store).await?;
    let summary = TaskMutationSummary {
        id: prepared.task_id.clone(),
        title: prepared.confirmation.title.to_string(),
        status: prepared.confirmation.status,
    };
    delete_prepared(&prepared, store)?;
    Ok(TaskMutationResult {
        outcome: DeleteTaskOutcome::Deleted,
        task: Some(summary),
    })
}

struct PreparedRemoval {
    project: Project,
    task_id: TaskId,
    confirmation: RemoveTaskConfirmation,
}

async fn prepare_removal(
    task_id: &TaskId,
    store: &impl TaskVault,
    project_store: &impl ProjectStore,
) -> Result<PreparedRemoval, RemoveTaskError> {
    let project = resolve_task_project::execute(task_id.clone(), project_store).await?;
    let record = TaskVault::get_task_record(store, &project, task_id)
        .map_err(|error| RemoveTaskError::WriteStore(anyhow::Error::new(error)))?
        .ok_or_else(|| RemoveTaskError::TaskNotFound {
            id: task_id.clone(),
        })?;
    let title = TaskTitle::try_new(record.title.clone()).map_err(|source| {
        RemoveTaskError::InvalidTitle {
            id: task_id.clone(),
            source,
        }
    })?;
    ensure_no_dependents(task_id, store, project_store).await?;
    let deletion = store
        .task_deletion(&project)
        .map_err(|error| RemoveTaskError::WriteStore(anyhow::Error::new(error)))?;
    let confirmation = RemoveTaskConfirmation {
        deletion,
        task_identifier: task_id.clone(),
        project: project.title.clone(),
        title: title.clone(),
        status: record.status,
        file_path: record.locator.clone(),
        attachments: record
            .attachments
            .iter()
            .flat_map(|attachments| attachments.existing().map(std::path::Path::to_path_buf))
            .collect(),
        revision: super::task_revision(&record),
    };
    Ok(PreparedRemoval {
        project,
        task_id: task_id.clone(),
        confirmation,
    })
}

async fn validate_removal(
    prepared: &PreparedRemoval,
    store: &impl TaskVault,
    project_store: &impl ProjectStore,
) -> Result<(), RemoveTaskError> {
    let project = resolve_task_project::execute(prepared.task_id.clone(), project_store).await?;
    if project.obsidian_vault != prepared.project.obsidian_vault {
        return Err(RemoveTaskError::DeletionChanged);
    }
    store
        .task_deletion(&project)
        .map_err(|error| RemoveTaskError::WriteStore(anyhow::Error::new(error)))?;
    ensure_no_dependents(&prepared.task_id, store, project_store).await?;
    validate_target_revision(prepared, store)
}

fn validate_target_revision(
    prepared: &PreparedRemoval,
    store: &impl TaskVault,
) -> Result<(), RemoveTaskError> {
    let current = TaskVault::get_task_record(store, &prepared.project, &prepared.task_id)
        .map_err(|error| RemoveTaskError::WriteStore(anyhow::Error::new(error)))?
        .ok_or_else(|| RemoveTaskError::TaskNotFound {
            id: prepared.task_id.clone(),
        })?;
    super::ensure_task_revision(Some(&prepared.confirmation.revision), &current)?;
    Ok(())
}

fn delete_prepared(
    prepared: &PreparedRemoval,
    store: &impl TaskVault,
) -> Result<(), RemoveTaskError> {
    commit_task_writes(
        store,
        &prepared.project,
        vec![ExpectedTaskRevision {
            id: prepared.task_id.clone(),
            revision: prepared.confirmation.revision.clone(),
        }],
        vec![TaskWrite::DeleteNote {
            deletion: prepared.confirmation.deletion.clone(),
            id: prepared.task_id.clone(),
        }],
    )
    .map_err(Into::into)
}

async fn ensure_no_dependents(
    task_id: &TaskId,
    store: &impl TaskVault,
    project_store: &impl ProjectStore,
) -> Result<(), RemoveTaskError> {
    let dependents = find_dependents(task_id, store, project_store).await?;
    if !dependents.is_empty() {
        return Err(RemoveTaskError::HasDependents {
            target: task_id.clone(),
            dependents,
        });
    }
    Ok(())
}

async fn find_dependents(
    target: &TaskId,
    store: &impl TaskVault,
    project_store: &impl ProjectStore,
) -> Result<Vec<TaskId>, RemoveTaskError> {
    let projects = list_projects::execute(ProjectStatusFilter::IncludingPaused, project_store)
        .await
        .map_err(|error| RemoveTaskError::ReadDependents(anyhow::Error::new(error)))?;
    let mut dependents = Vec::new();
    for project in projects {
        dependents.extend(project_dependents(target, store, &project)?);
    }
    dependents.sort();
    dependents.dedup();
    Ok(dependents)
}

fn project_dependents(
    target: &TaskId,
    store: &impl TaskVault,
    project: &Project,
) -> Result<Vec<TaskId>, RemoveTaskError> {
    let records = store
        .list_task_dependencies(project)
        .map_err(|error| RemoveTaskError::ReadDependents(anyhow::Error::new(error)))?;
    records
        .into_iter()
        .filter_map(|(id, record)| dependent_id(id, record, target).transpose())
        .collect()
}

fn dependent_id(
    id: TaskId,
    record: TaskDependencyRecord,
    target: &TaskId,
) -> Result<Option<TaskId>, RemoveTaskError> {
    match record.blocked_by {
        StoredBlockedBy::Valid(blocked_by) => Ok(blocked_by
            .iter()
            .any(|blocker| blocker == target)
            .then_some(id)),
        StoredBlockedBy::Absent => Ok(None),
        StoredBlockedBy::Malformed { raw, reason } => Err(RemoveTaskError::MalformedBlockedBy {
            task: id,
            path: Box::new(record.locator),
            raw: raw.into_boxed_str(),
            reason: reason.into_boxed_str(),
        }),
    }
}
