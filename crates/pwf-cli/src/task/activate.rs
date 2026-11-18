use clap::Args;
use pwf_client::{pb::ActivateTaskStart, task::TaskClient};
use pwf_models::settings::UserSettings;

use super::batch::Identifiers;

#[derive(Args, Debug)]
pub struct Arguments {
    #[command(flatten)]
    pub(crate) identifier: Identifiers,
    /// Confirm removal of a closed task's completion data without prompting.
    #[arg(long = "yes", short = 'y')]
    pub(crate) assume_yes: bool,
}

use super::render::{TaskMutationAction, render_mutation};
use crate::{
    confirmation::{CliConfirmationClient, ConfirmationMode, confirmed_request_error},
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
    let confirmation_mode = if arguments.assume_yes {
        ConfirmationMode::AssumeYes
    } else {
        ConfirmationMode::Prompt
    };
    let confirmation_client = CliConfirmationClient::new(console, confirmation_mode);
    let outcome = client
        .activate_task(
            ActivateTaskStart { id: id.to_string() },
            confirmation_client,
        )
        .await
        .map_err(|error| confirmed_request_error(error, "task activation"))?;
    match outcome.outcome {
        Some(pwf_client::pb::activate_task_result::Outcome::Activated(result)) => render_mutation(
            TaskMutationAction::Activated,
            id.as_ref(),
            result.task.as_ref(),
            settings,
            console.color(),
        ),
        Some(pwf_client::pb::activate_task_result::Outcome::AlreadyActive(result)) => {
            render_mutation(
                TaskMutationAction::AlreadyActive,
                id.as_ref(),
                result.task.as_ref(),
                settings,
                console.color(),
            )
        }
        Some(pwf_client::pb::activate_task_result::Outcome::Aborted(_)) => {
            Ok(format!("# activate {id}: aborted\nnothing changed."))
        }
        None => Err(anyhow::anyhow!(
            "pwf-server returned an invalid activation outcome"
        )),
    }
}
