use clap::Args;
use pwf_client::{pb::CompleteTaskRequest, task::TaskClient};
use pwf_models::{settings::UserSettings, task::TaskReport};

use super::batch::Identifiers;
use crate::console::Console;

#[derive(Args, Debug)]
pub struct Arguments {
    #[command(flatten)]
    pub(crate) identifier: Identifiers,
    /// Append a completion report.
    #[arg(short = 'r', long)]
    pub(crate) report: Option<String>,
    /// Commit range(s) to record as provenance (repeat or comma-separate).
    #[arg(long)]
    pub(crate) commits: Vec<String>,
}

use super::render::{TaskMutationAction, render_mutation};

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
    let result = client
        .complete_task(CompleteTaskRequest {
            id: id.to_string(),
            report: arguments
                .report
                .as_deref()
                .map(str::parse::<TaskReport>)
                .transpose()
                .map_err(|error| anyhow::anyhow!(error.to_string()))?
                .map(|report| report.to_string()),
            commits: arguments.commits.clone(),
            expected_revision: None,
        })
        .await
        .map_err(crate::rpc_error)?;
    render_mutation(
        TaskMutationAction::Done,
        id.as_ref(),
        result.task.as_ref(),
        settings,
        console.color(),
    )
}
