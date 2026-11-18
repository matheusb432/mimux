//! Shows and changes this box's default project scope in its client configuration.

use clap::{Args, Subcommand};
use pwf_client::config::{ClientConfig, client_config_path};
use pwf_models::project::{ProjectId, ProjectIdSet};

#[derive(Args, Debug)]
pub struct Arguments {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand, Debug)]
enum Command {
    /// Show the projects that task lists and the terminal UI cover by default.
    Show(OutputArguments),
    /// Limit default task lists and the terminal UI to these projects.
    Set(SetArguments),
    /// Remove the default scope so that task lists cover every active project.
    Clear(OutputArguments),
}

#[derive(Args, Debug)]
struct OutputArguments {
    /// Print `{"projects": [...]}`, or `{"projects": null}` without a scope.
    #[arg(long)]
    json: bool,
}

#[derive(Args, Debug)]
struct SetArguments {
    /// Project IDs, in display order.
    #[arg(value_name = "PROJECT", required = true, value_parser = crate::project::parse_project_id)]
    projects: Vec<ProjectId>,
    #[command(flatten)]
    output: OutputArguments,
}

pub fn run(arguments: &Arguments) -> anyhow::Result<String> {
    let path = client_config_path()?;
    let (config, output) = match &arguments.command {
        Command::Show(output) => (ClientConfig::load_from(&path)?, output),
        Command::Set(set) => {
            let scope = ProjectIdSet::try_new(set.projects.iter().cloned())
                .map_err(|error| anyhow::anyhow!("The project scope {error}."))?;
            (
                ClientConfig::store_default_project_scope(&path, Some(&scope))?,
                &set.output,
            )
        }
        Command::Clear(output) => (
            ClientConfig::store_default_project_scope(&path, None)?,
            output,
        ),
    };
    render(config.default_project_scope.as_ref(), output.json)
}

fn render(scope: Option<&ProjectIdSet>, json: bool) -> anyhow::Result<String> {
    if json {
        let projects = scope.map(|scope| scope.iter().map(ToString::to_string).collect::<Vec<_>>());
        return Ok(serde_json::to_string_pretty(
            &serde_json::json!({ "projects": projects }),
        )?);
    }
    Ok(scope.map_or_else(
        || "No default project scope; task lists cover every active project.".to_string(),
        |scope| format!("Default project scope: {scope}"),
    ))
}
