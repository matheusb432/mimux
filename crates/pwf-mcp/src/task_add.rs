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
    directory: Option<&std::path::Path>,
    parameters: Parameters,
) -> Result<String, ToolError> {
    let project_id = project::require(client, parameters.project.as_deref(), directory).await?;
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
    let locator = client
        .task()
        .get_task_record(pb::GetTaskRecordRequest {
            id: created.id.clone(),
        })
        .await
        .map_err(ToolError::from)
        .and_then(|response| {
            response
                .record
                .map(|record| record.locator)
                .ok_or(ToolError::UnexpectedResponse("task record omitted"))
        });
    Ok(created_output(
        &created.id,
        locator,
        &created.created_groups,
    ))
}

/// Reports the created task even when reading its path failed, so the caller does not add it
/// again.
fn created_output(
    id: &str,
    locator: Result<String, ToolError>,
    created_groups: &[String],
) -> String {
    let mut output = match locator {
        Ok(locator) => format!("{id} created: {locator}\n"),
        Err(error) => format!(
            "{id} created\nwarning: the task was saved, but reading its path failed, so do not add it again: {error}\n"
        ),
    };
    vocabulary::push_created_groups(&mut output, created_groups);
    output
}

#[cfg(test)]
mod tests {
    use super::created_output;
    use crate::ToolError;

    #[test]
    fn a_failed_path_read_still_reports_the_created_id_with_a_warning() {
        let output = created_output(
            "FOO-0003",
            Err(ToolError::InvalidInput(
                "cannot read the task directory".into(),
            )),
            &["release_prep".into()],
        );

        assert!(
            output.starts_with("FOO-0003 created\nwarning: "),
            "{output}"
        );
        assert!(
            output.contains("do not add it again: cannot read the task directory\n"),
            "{output}"
        );
        assert!(output.ends_with("created group release_prep\n"), "{output}");
    }
}
