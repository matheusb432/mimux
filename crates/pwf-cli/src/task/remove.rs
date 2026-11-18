use clap::Args;
use pwf_client::{
    pb::{DeleteTaskStart, delete_task_result},
    task::TaskClient,
};
use pwf_models::settings::UserSettings;

use super::batch::Identifiers;

#[derive(Args, Debug)]
pub struct Arguments {
    #[command(flatten)]
    pub(crate) identifier: Identifiers,
    /// Skip the removal confirmation (assume yes).
    #[arg(long = "yes", short = 'y')]
    pub(crate) assume_yes: bool,
}

use super::render::{TaskMutationAction, render_mutation};
use crate::{
    confirmation::{CliConfirmationClient, confirmed_request_error},
    console::Console,
};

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
    let confirmation_mode = console.confirmation_mode(arguments.assume_yes)?;

    let confirmation_client = CliConfirmationClient::new(console, confirmation_mode);
    let outcome = client
        .delete_task(DeleteTaskStart { id: id.to_string() }, confirmation_client)
        .await
        .map_err(|error| confirmed_request_error(error, "task removal"))?;

    match outcome.outcome.as_ref() {
        Some(delete_task_result::Outcome::Deleted(deleted)) => render_mutation(
            TaskMutationAction::Removed,
            id.as_ref(),
            deleted.task.as_ref(),
            settings,
            console.color(),
        ),
        Some(delete_task_result::Outcome::Aborted(_)) => {
            Ok(format!("# remove {id}: aborted\nnothing deleted."))
        }
        None => Err(anyhow::anyhow!(
            "pwf-server returned an invalid removal outcome"
        )),
    }
}
