//! Parses and dispatches managed-project commands.

use clap::{Args, Subcommand};
use pwf_client::project::ProjectClient;
use pwf_models::{
    project::{
        ProjectId, ProjectName, ProjectSelector, ProjectSelectorError, ProjectSourceValue,
        ProjectTasksPath,
    },
    settings::ProjectStatusColors,
};

use crate::console::Console;

pub mod add;
pub mod add_vault;
pub mod edit;
pub mod get;
pub mod list;
mod output;
pub mod pause;
pub mod remove;
pub mod rename;
pub(crate) mod resolve;
pub mod resume;

pub(crate) use resolve::resolve_project_id;

#[derive(Args, Debug)]
pub struct Arguments {
    #[command(subcommand)]
    pub command: Option<Command>,
}

#[derive(Subcommand, Debug)]
pub enum Command {
    /// Lists registered projects in ascending title order.
    #[command(name = "list", visible_alias = "ls")]
    List(list::Arguments),
    /// Gets one registered project.
    Get(get::Arguments),
    /// Adds one registered project.
    Add(add::Arguments),
    /// registers a project in an obsidian vault.
    AddVault(add_vault::Arguments),
    /// Edits one registered project's source.
    Edit(edit::Arguments),
    /// Pauses one registered project.
    Pause(pause::Arguments),
    /// Removes one registered project from mimux's project list and drops pwf's and gtl's
    /// settings for it, keeping its task files, notes, and checkout on disk.
    #[command(visible_alias = "rm")]
    Remove(remove::Arguments),
    /// Renames one registered project and its task files.
    Rename(rename::Arguments),
    /// Resumes one registered project.
    Resume(resume::Arguments),
}

pub async fn run(
    arguments: Arguments,
    console: Console,
    colors: ProjectStatusColors,
    client: &ProjectClient,
) -> anyhow::Result<String> {
    let Some(command) = arguments.command else {
        return Ok(crate::command::project_help());
    };

    let output = match command {
        Command::List(arguments) => list::run(arguments, console, colors, client).await?,
        Command::Get(arguments) => get::run(arguments, client).await?,
        Command::AddVault(arguments) => add_vault::run(arguments, console, colors, client).await?,
        Command::Add(arguments) => add::run(arguments, console, colors, client).await?,
        Command::Edit(arguments) => edit::run(arguments, console, colors, client).await?,
        Command::Pause(arguments) => pause::run(arguments, console, colors, client).await?,
        Command::Remove(arguments) => remove::run(arguments, console, colors, client).await?,
        Command::Rename(arguments) => rename::run(arguments, console, colors, client).await?,
        Command::Resume(arguments) => resume::run(arguments, console, colors, client).await?,
    };
    Ok(output)
}

/// Reads a project by ID or title, paused or not; the server's not-found error lists the choices.
async fn get_project_including_paused(
    client: &ProjectClient,
    selector: &ProjectSelector,
) -> anyhow::Result<pwf_client::pb::GetProjectResponse> {
    client
        .get_project(pwf_client::pb::GetProjectRequest {
            project: selector.to_string(),
            status: pwf_client::pb::ProjectStatusFilter::IncludingPaused as i32,
        })
        .await
        .map_err(crate::rpc_error)
}

/// Reads the canonical ID of a project selected by ID or title, paused or not.
async fn get_project_id_including_paused(
    client: &ProjectClient,
    selector: &ProjectSelector,
) -> anyhow::Result<ProjectId> {
    let project = get_project_including_paused(client, selector).await?;
    ProjectId::try_new(project.id)
        .map_err(|error| anyhow::anyhow!("pwf-server returned an invalid project ID: {error}"))
}

pub(crate) fn parse_project_selector(raw: &str) -> Result<ProjectSelector, String> {
    raw.parse()
        .map_err(|error: ProjectSelectorError| error.to_string())
}

pub(crate) fn parse_project_id(raw: &str) -> Result<ProjectId, String> {
    ProjectId::try_new(raw)
        .map_err(|_| "project id must contain two to four ASCII letters".to_string())
}

fn parse_project_title(raw: &str) -> Result<ProjectName, String> {
    ProjectName::try_new(raw).map_err(|error| error.to_string())
}

fn parse_project_source(raw: &str) -> Result<ProjectSourceValue, String> {
    ProjectSourceValue::try_new(raw)
        .map_err(|_| "project source value must not be blank".to_string())
}

fn parse_project_tasks(raw: &str) -> Result<ProjectTasksPath, String> {
    ProjectTasksPath::try_new(raw).map_err(|_| "project tasks path must not be blank".to_string())
}
