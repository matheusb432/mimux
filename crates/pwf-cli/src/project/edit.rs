use clap::Args;
use pwf_client::{
    pb::{ProjectFields, RenameProjectRequest, UpdateProjectRequest},
    project::{ProjectClient, project_landing_message},
};
use pwf_models::project::{
    ProjectId, ProjectLanding, ProjectLandingCommand, ProjectSelector, ProjectSourceValue,
    ProjectTasksPath,
};

use super::{output, parse_project_selector, parse_project_source, parse_project_tasks};
use crate::edit::string_field_edit;

const UPDATES: &str = "project_updates";

#[derive(Args, Debug)]
#[command(group(clap::ArgGroup::new(UPDATES).required(true).multiple(true)))]
pub struct Arguments {
    /// Outputs the result as JSON.
    #[arg(long)]
    pub json: bool,
    /// Project ID or name.
    #[arg(value_parser = parse_project_selector)]
    pub id: ProjectSelector,
    /// Replacement project source directory.
    #[arg(long, value_parser = parse_project_source, group = UPDATES, conflicts_with = "clear_source")]
    pub source: Option<ProjectSourceValue>,
    /// remove the source directory; sessions will be unavailable.
    #[arg(long, group = UPDATES)]
    pub clear_source: bool,
    /// Obsidian vault root whose existing .trash receives removed tasks.
    #[arg(long, group = UPDATES, conflicts_with = "clear_obsidian_vault")]
    pub obsidian_vault: Option<pwf_models::project::ObsidianVault>,
    /// Permanently delete removed tasks instead of moving them to an Obsidian trash folder.
    #[arg(long, group = UPDATES)]
    pub clear_obsidian_vault: bool,
    /// Enable or disable the task snapshot named after its project folder.
    #[arg(long, group = UPDATES, action = clap::ArgAction::Set)]
    pub snapshot_enabled: Option<bool>,
    /// How `pwf task land` finishes a task: off refuses it, as for projects that merge through
    /// pull requests; builtin fast-forwards main here and on the peer boxes and removes the
    /// worktree.
    #[arg(long, value_enum, group = UPDATES, conflicts_with = "land_command")]
    pub land: Option<LandChoice>,
    /// Land tasks by running this command in the task's worktree, such as `just land`; pwf then
    /// checks that main contains the branch before closing the tasks.
    #[arg(long, value_name = "COMMAND", group = UPDATES)]
    pub land_command: Option<ProjectLandingCommand>,
    /// Move the task directory to this missing or empty directory, keeping task IDs, file
    /// contents, and numbering. The old directory stays intact if any step fails.
    #[arg(long, value_parser = parse_project_tasks, group = UPDATES)]
    pub tasks: Option<ProjectTasksPath>,
}

impl Arguments {
    fn updates_registry_fields(&self) -> bool {
        self.source.is_some()
            || self.clear_source
            || self.obsidian_vault.is_some()
            || self.clear_obsidian_vault
            || self.snapshot_enabled.is_some()
            || self.land.is_some()
            || self.land_command.is_some()
    }

    fn landing(&self) -> Option<ProjectLanding> {
        match (&self.land, &self.land_command) {
            (_, Some(command)) => Some(ProjectLanding::Command(command.clone())),
            (Some(LandChoice::Off), None) => Some(ProjectLanding::Off),
            (Some(LandChoice::Builtin), None) => Some(ProjectLanding::Builtin),
            (None, None) => None,
        }
    }
}

#[derive(Debug, Clone, Copy, clap::ValueEnum)]
pub enum LandChoice {
    Off,
    Builtin,
}

pub(super) async fn run(
    arguments: Arguments,
    console: crate::console::Console,
    colors: pwf_models::settings::ProjectStatusColors,
    client: &ProjectClient,
) -> anyhow::Result<String> {
    let id = super::get_project_id_including_paused(client, &arguments.id).await?;
    if let Some(tasks) = &arguments.tasks {
        relocate_tasks(client, &id, tasks).await?;
    }
    if arguments.updates_registry_fields() {
        update_registry_fields(&arguments, &id, client).await?;
    }
    let project = super::get_project_including_paused(client, &id.into()).await?;
    if arguments.json {
        output::render_response(project)
    } else {
        Ok(output::render_mutation(
            output::ProjectMutationAction::Edited,
            project,
            colors,
            console.color(),
        ))
    }
}

/// Renames the project to its own identity with a new task directory, so the server stages the
/// move and keeps the source until the registry and files both commit.
async fn relocate_tasks(
    client: &ProjectClient,
    id: &ProjectId,
    tasks: &ProjectTasksPath,
) -> anyhow::Result<()> {
    let current = super::get_project_including_paused(client, &id.clone().into()).await?;
    client
        .rename_project(RenameProjectRequest {
            current_id: id.to_string(),
            fields: Some(ProjectFields {
                id: current.id,
                title: current.title,
                source_kind: current.source_kind,
                source_value: current.source_value,
                tasks_kind: current.tasks_kind,
                tasks_path: tasks.to_string(),
                obsidian_vault: current.obsidian_vault,
                snapshot_enabled: current.snapshot_enabled,
            }),
        })
        .await
        .map_err(crate::rpc_error)?;
    Ok(())
}

async fn update_registry_fields(
    arguments: &Arguments,
    id: &ProjectId,
    client: &ProjectClient,
) -> anyhow::Result<()> {
    client
        .update_project(UpdateProjectRequest {
            id: id.to_string(),
            snapshot_enabled: arguments.snapshot_enabled,
            landing: arguments.landing().map(project_landing_message),
            source_value: string_field_edit(
                arguments.source.as_ref().map(ToString::to_string),
                arguments.clear_source,
            ),
            obsidian_vault: string_field_edit(
                arguments.obsidian_vault.as_ref().map(ToString::to_string),
                arguments.clear_obsidian_vault,
            ),
        })
        .await
        .map_err(crate::rpc_error)?;
    Ok(())
}
