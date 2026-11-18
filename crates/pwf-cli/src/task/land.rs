use clap::Args;
use pwf_client::{project::ProjectClient, task::TaskClient};
use pwf_land::{LandError, LandRequest};
use pwf_models::{session::SessionTaskIds, task::TaskReport};

use super::batch::Identifiers;

#[derive(Args, Debug)]
pub struct Arguments {
    #[command(flatten)]
    identifier: Identifiers,
    /// Completion report recorded on each task.
    #[arg(short = 'r', long)]
    report: TaskReport,
}

pub(super) async fn run(
    arguments: &Arguments,
    tasks: &TaskClient,
    projects: &ProjectClient,
) -> anyhow::Result<String> {
    let task_ids = SessionTaskIds::try_new(arguments.identifier.ids().iter().cloned())
        .map_err(|error| anyhow::anyhow!("{error}"))?;
    let request = LandRequest {
        task_ids,
        report: arguments.report.clone(),
        directory: std::env::current_dir()?,
    };
    match pwf_land::land_tasks(tasks, projects, request).await {
        Ok(outcome) => Ok(outcome.to_string()),
        Err(LandError::Client { context, source }) => {
            Err(crate::rpc_error(source).context(context))
        }
        Err(error) => Err(anyhow::anyhow!("{error}")),
    }
}
