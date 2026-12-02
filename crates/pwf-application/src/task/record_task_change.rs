use pwf_wire::{
    change::{BoxName, NewTaskChange, TaskChange, TaskChangeKind, TaskChangeOrigin, TaskRequest},
    project::ProjectStatusFilter,
    task::TaskMutationSummary,
};

use super::get_task_record;
use crate::ports::{
    project_store::ProjectStore,
    task_change_log::{NewTaskRequest, TaskChangeLog, TaskChangeLogError},
    task_vault::TaskVault,
};

/// Describes a completed server mutation and the request that caused it.
#[derive(Debug, Clone)]
pub struct RecordTaskChange {
    pub task: TaskMutationSummary,
    pub kind: TaskChangeKind,
    pub box_name: Option<BoxName>,
    /// Stores the result for replay when the client supplied a request ID.
    pub request: Option<TaskRequest>,
}

/// Appends the change with the resulting file revision, read after the write. A failed read
/// still records the change without a revision so that watchers and retries observe it.
#[cqrsy::command]
pub async fn execute(
    command: RecordTaskChange,
    store: &impl TaskVault,
    project_store: &impl ProjectStore,
    log: &impl TaskChangeLog,
) -> Result<TaskChange, TaskChangeLogError> {
    let RecordTaskChange {
        task,
        kind,
        box_name,
        request,
    } = command;
    let (status, revision) = match kind {
        TaskChangeKind::Deleted => (task.status, None),
        TaskChangeKind::Created | TaskChangeKind::Updated => {
            match get_task_record::load(
                &task.id,
                store,
                project_store,
                ProjectStatusFilter::ActiveOnly,
            )
            .await
            {
                Ok(loaded) => (loaded.record.status, Some(loaded.record.revision)),
                Err(_) => (task.status, None),
            }
        }
    };
    let change = NewTaskChange {
        task_id: task.id.clone(),
        kind,
        status: Some(status),
        revision,
        origin: TaskChangeOrigin::Request {
            box_name,
            request_id: request.as_ref().map(|request| request.id.clone()),
        },
    };
    log.record(
        change,
        request.map(|request| NewTaskRequest { request, task }),
    )
    .await
}
