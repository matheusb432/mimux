use clap::Args;
use pwf_client::{
    pb::{ProjectFields, RenameProjectRequest},
    project::ProjectClient,
};
use pwf_models::project::{
    ProjectId, ProjectName, ProjectSelector, ProjectSourceValue, ProjectTasksPath,
};

use super::{
    output, parse_project_id, parse_project_selector, parse_project_source, parse_project_tasks,
    parse_project_title,
};

#[derive(Args, Debug)]
pub struct Arguments {
    /// Outputs the result as JSON.
    #[arg(long)]
    pub json: bool,
    /// Existing project ID or name.
    #[arg(value_parser = parse_project_selector)]
    pub current_id: ProjectSelector,
    /// Project ID, which stays the current one: mimux's project list owns IDs.
    #[arg(value_parser = parse_project_id)]
    pub destination_id: ProjectId,
    /// Replacement project title.
    #[arg(long, value_parser = parse_project_title)]
    pub title: ProjectName,
    /// Replacement project source directory.
    #[arg(long, value_parser = parse_project_source)]
    pub source: Option<ProjectSourceValue>,
    /// Replacement task directory.
    #[arg(long, value_parser = parse_project_tasks)]
    pub tasks: ProjectTasksPath,
}

pub(super) async fn run(
    arguments: Arguments,
    console: crate::console::Console,
    colors: pwf_models::settings::ProjectStatusColors,
    client: &ProjectClient,
) -> anyhow::Result<String> {
    let current = super::get_project_including_paused(client, &arguments.current_id).await?;
    let current_id = current.id.clone();
    let fields = ProjectFields {
        obsidian_vault: current.obsidian_vault,
        snapshot_enabled: current.snapshot_enabled,
        id: arguments.destination_id.to_string(),
        title: arguments.title.to_string(),
        source_kind: arguments
            .source
            .as_ref()
            .map(|_| "directory".to_string())
            .or(current.source_kind),
        source_value: arguments
            .source
            .map(|source| source.to_string())
            .or(current.source_value),
        tasks_kind: "directory".to_string(),
        tasks_path: arguments.tasks.to_string(),
    };
    let renamed = client
        .rename_project(RenameProjectRequest {
            current_id,
            fields: Some(fields),
        })
        .await
        .map_err(crate::rpc_error)?;
    if arguments.json {
        output::render_response(renamed)
    } else {
        Ok(output::render_mutation(
            output::ProjectMutationAction::Renamed,
            renamed,
            colors,
            console.color(),
        ))
    }
}
