use clap::Args;
use pwf_client::{pb, task::TaskClient};
use pwf_models::settings::UserSettings;

use super::{
    batch::Identifiers,
    render::{TaskMutationAction, render_mutation},
};
use crate::console::Console;

#[derive(Args, Debug)]
pub struct Arguments {
    #[command(flatten)]
    pub(crate) identifier: Identifiers,
}

pub(super) async fn run(
    arguments: &Arguments,
    console: Console,
    settings: &UserSettings,
    client: &TaskClient,
) -> anyhow::Result<String> {
    super::batch::run(arguments.identifier.ids(), async |id| {
        run_one(id, console, settings, client).await
    })
    .await
}

async fn run_one(
    id: &pwf_models::task::TaskId,
    console: Console,
    settings: &UserSettings,
    client: &TaskClient,
) -> anyhow::Result<String> {
    let response = client
        .backlog_task(pb::BacklogTaskRequest { id: id.to_string() })
        .await
        .map_err(crate::rpc_error)?;
    let (action, task) = match response.outcome {
        Some(pb::backlog_task_response::Outcome::Backlogged(result)) => {
            (TaskMutationAction::Backlogged, result.task)
        }
        Some(pb::backlog_task_response::Outcome::AlreadyBacklogged(result)) => {
            (TaskMutationAction::AlreadyBacklogged, result.task)
        }
        None => anyhow::bail!("pwf-server returned an invalid backlog outcome"),
    };
    render_mutation(
        action,
        id.as_ref(),
        task.as_ref(),
        settings,
        console.color(),
    )
}
