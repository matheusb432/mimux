use clap::Args;
use pwf_client::{pb::CancelTaskRequest, task::TaskClient};
use pwf_models::{settings::UserSettings, task::TaskReport};

use super::{
    batch::Identifiers,
    render::{TaskMutationAction, render_mutation},
};
use crate::console::Console;

#[derive(Args, Debug)]
pub struct Arguments {
    #[command(flatten)]
    pub(crate) identifier: Identifiers,
    /// Required cancellation report: what was tried and why work stopped.
    #[arg(short = 'r', long)]
    pub(crate) report: Option<String>,
    /// Commit range(s) to record as provenance (repeat or comma-separate).
    #[arg(long)]
    pub(crate) commits: Vec<String>,
}

pub(super) async fn run(
    arguments: &Arguments,
    console: Console,
    settings: &UserSettings,
    client: &TaskClient,
) -> anyhow::Result<String> {
    super::batch::run(arguments.identifier.ids(), async |id| {
        run_one(arguments, id, console, settings, client).await
    })
    .await
}

async fn run_one(
    arguments: &Arguments,
    id: &pwf_models::task::TaskId,
    console: Console,
    settings: &UserSettings,
    client: &TaskClient,
) -> anyhow::Result<String> {
    let report = arguments
        .report
        .as_deref()
        .ok_or_else(|| anyhow::anyhow!("-r is required for cancel."))?
        .parse::<TaskReport>()
        .map_err(|error| anyhow::anyhow!(error.to_string()))?;
    let command = CancelTaskRequest {
        id: id.to_string(),
        report: report.to_string(),
        commits: arguments.commits.clone(),
        expected_revision: None,
    };
    let result = client
        .cancel_task(command)
        .await
        .map_err(crate::rpc_error)?;
    render_mutation(
        TaskMutationAction::Cancelled,
        id.as_ref(),
        result.task.as_ref(),
        settings,
        console.color(),
    )
}
