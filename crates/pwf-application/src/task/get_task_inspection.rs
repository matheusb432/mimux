use pwf_models::task::TaskBody;
use pwf_wire::task::{GetTaskInspection, TaskInspection, TaskInspectionOutcome};

use super::get_task_record::{self, GetTaskRecordError};
use crate::ports::{
    project_store::ProjectStore, task_groups::TaskGroupStore, task_vault::TaskVault,
};

#[cqrsy::query]
pub async fn execute(
    query: &GetTaskInspection,
    store: &impl TaskVault,
    project_store: &impl ProjectStore,
    groups: &impl TaskGroupStore,
) -> Result<TaskInspection, GetTaskRecordError> {
    let grouped = get_task_record::execute(&query.id, store, project_store, groups).await?;
    let record = grouped.record;
    let metadata = match record.parse_metadata() {
        Ok(metadata) => TaskInspectionOutcome::Valid(metadata),
        Err(error) => TaskInspectionOutcome::Repair {
            title_raw: record.title,
            diagnostic: error.to_string(),
        },
    };
    Ok(TaskInspection {
        id: record.id,
        status: record.status,
        revision: record.revision,
        locator: record.locator,
        attachments: record.attachments,
        group: grouped.group,
        fold_choice: grouped.fold_choice,
        claim: None,
        metadata,
        body: query.include_body.then(|| TaskBody::new(record.body)),
    })
}
