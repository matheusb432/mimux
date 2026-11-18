use pwf_client::PwfClient;
use pwf_land::LandRequest;
use pwf_models::{session::SessionTaskIds, task::TaskReport};
use schemars::JsonSchema;
use serde::Deserialize;

use crate::{ToolError, vocabulary};

#[derive(Debug, Deserialize, JsonSchema)]
pub(crate) struct Parameters {
    /// Task IDs the worktree holds.
    ids: Vec<String>,
    /// Completion report for each task.
    report: String,
}

/// Lands from the worktree on the tasks' branch, else the one this process started in.
pub(crate) async fn execute(
    client: &PwfClient,
    parameters: Parameters,
) -> Result<String, ToolError> {
    let ids = parameters
        .ids
        .iter()
        .map(|id| vocabulary::task_id(id))
        .collect::<Result<Vec<_>, _>>()?;
    let task_ids =
        SessionTaskIds::try_new(ids).map_err(|error| ToolError::InvalidInput(error.to_string()))?;
    let report = TaskReport::try_new(parameters.report)
        .map_err(|_| ToolError::InvalidInput("report must not be blank".to_string()))?;
    let directory = std::env::current_dir()
        .map_err(|error| ToolError::InvalidInput(format!("no working directory: {error}")))?;
    let outcome = pwf_land::land_tasks(
        &client.task(),
        &client.project(),
        LandRequest {
            task_ids,
            report,
            directory,
        },
    )
    .await?;
    Ok(format!("{outcome}\n"))
}
