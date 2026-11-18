use clap::Args;
use pwf_client::{pb::CloneTaskRequest, project::ProjectClient, task::TaskClient};
use pwf_models::{project::ProjectSelector, settings::UserSettings};

use super::{
    batch::Identifiers,
    render::{TaskMutationAction, render_mutation},
};
use crate::console::Console;

#[derive(Args, Debug)]
pub struct Arguments {
    #[command(flatten)]
    identifier: Identifiers,
    /// Destination project ID or name; defaults to the source task's project.
    #[arg(long, value_name = "PROJECT", value_parser = crate::project::parse_project_selector)]
    project: Option<ProjectSelector>,
    #[command(flatten)]
    request_id: super::RequestIdArguments,
}

pub(super) async fn run(
    arguments: &Arguments,
    console: Console,
    settings: &UserSettings,
    client: &TaskClient,
    projects: &ProjectClient,
) -> Result<String, crate::error::Error> {
    if arguments.identifier.ids().len() > 1 && arguments.request_id.request_id.is_some() {
        return Err(anyhow::anyhow!(
            "--request-id requires a single task ID; omit it to clone multiple tasks"
        )
        .into());
    }
    let project_id = match arguments.project.as_ref() {
        Some(id) => Some(
            crate::project::resolve_project_id(id, projects)
                .await?
                .into_inner(),
        ),
        None => None,
    };
    super::batch::run(arguments.identifier.ids(), async |id| {
        let result = client
            .clone_task(CloneTaskRequest {
                id: id.to_string(),
                project_id: project_id.clone(),
                request_id: Some(arguments.request_id.resolve()?),
            })
            .await
            .map_err(crate::rpc_error)?;
        render_mutation(
            TaskMutationAction::Cloned,
            &result.id,
            result.task.as_ref(),
            settings,
            console.color(),
        )
    })
    .await
    .map_err(Into::into)
}
