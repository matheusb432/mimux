use clap::Args;
use pwf_client::project::ProjectClient;
use pwf_models::project::ProjectSelector;

use super::{get_project_including_paused, output, parse_project_selector};

#[derive(Args, Debug)]
pub struct Arguments {
    /// Project ID or name.
    #[arg(value_parser = parse_project_selector)]
    pub id: ProjectSelector,
}

pub(super) async fn run(arguments: Arguments, client: &ProjectClient) -> anyhow::Result<String> {
    let project = get_project_including_paused(client, &arguments.id).await?;
    output::render_response(project)
}
