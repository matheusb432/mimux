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

/// Lands the tasks' worktree, looking from the calling agent's directory.
pub(crate) async fn execute(
    client: &PwfClient,
    directory: Option<&std::path::Path>,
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
    let directory = directory.ok_or_else(|| {
        ToolError::InvalidInput(
            "cannot determine the calling thread's working directory".to_string(),
        )
    })?;
    let outcome = pwf_land::land_tasks(
        &client.task(),
        &client.project(),
        LandRequest {
            task_ids,
            report,
            directory: directory.to_path_buf(),
        },
    )
    .await?;
    Ok(format!("{outcome}\n"))
}
