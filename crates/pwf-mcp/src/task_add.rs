use pwf_client::{PwfClient, pb};
use schemars::JsonSchema;
use serde::Deserialize;

use crate::{
    ToolError, project,
    vocabulary::{self, Tier},
};

#[derive(Debug, Deserialize, JsonSchema)]
pub(crate) struct Parameters {
    /// Project ID or name. Default: the project containing the working directory.
    project: Option<String>,
    title: String,
    /// Verbatim Markdown body.
    body: Option<String>,
    /// IDs of tasks that directly cause, supply, or must precede this one.
    blocked_by: Option<Vec<String>>,
    /// Letters, digits, and '_'; '-' becomes '_'.
    tags: Option<Vec<String>>,
    priority: Option<Tier>,
    effort: Option<Tier>,
    /// Group name or parent/child path, created if missing; names follow the tag rules.
    group: Option<String>,
    /// For blocked tasks: true folds it under its blocker in lists, false keeps its own row.
    followup: Option<bool>,
}

pub(crate) async fn execute(
    client: &PwfClient,
    parameters: Parameters,
) -> Result<String, ToolError> {
    let project_id = project::require(client, parameters.project.as_deref()).await?;
    let request_id = pwf_client::generate_request_id()
        .map_err(|error| ToolError::InvalidInput(error.to_string()))?;
    let created = client
        .task()
        .create_task(pb::CreateTaskRequest {
            project_id: project_id.to_string(),
            content: Some(pb::create_task_request::Content::Body(pb::CreateTaskBody {
                title: parameters.title,
                body: parameters.body.unwrap_or_default(),
            })),
            blocked_by: vocabulary::task_ids(&parameters.blocked_by.unwrap_or_default())?,
            effort: parameters.effort.map(|effort| effort.effort() as i32),
            tags: parameters.tags.unwrap_or_default(),
            priority: parameters
                .priority
                .map(|priority| priority.priority() as i32),
            request_id: Some(request_id.into_inner()),
            group: parameters.group.filter(|group| !group.trim().is_empty()),
            fold_choice: parameters.followup.map(vocabulary::fold_choice),
        })
        .await?;
    let record = client
        .task()
        .get_task_record(pb::GetTaskRecordRequest {
            id: created.id.clone(),
        })
        .await?
        .record
        .ok_or(ToolError::UnexpectedResponse("task record omitted"))?;
    let mut output = format!("{} created: {}\n", created.id, record.locator);
    vocabulary::push_created_groups(&mut output, &created.created_groups);
    Ok(output)
}
