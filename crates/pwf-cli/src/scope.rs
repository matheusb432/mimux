//! Shows this box's default project scope: the projects the active mimux profile shows.

use clap::{Args, Subcommand};
use pwf_client::project::{DefaultProjectScope, ProjectClient};

/// Where the default scope changes, since mimux's profiles own it.
const SCOPE_OWNER_HINT: &str = "pwf's default scope is the active mimux profile's projects; \
     change it with `mimux profile activate <profile>` or `mimux profile projects`.";

#[derive(Args, Debug)]
pub struct Arguments {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand, Debug)]
enum Command {
    /// Show the projects that task lists and the terminal UI cover by default: the active mimux
    /// profile's.
    Show(OutputArguments),
    /// Refuse, pointing at `mimux profile`, which owns the default scope.
    #[command(hide = true)]
    Set(SetArguments),
    /// Refuse, pointing at `mimux profile`, which owns the default scope.
    #[command(hide = true)]
    Clear(OutputArguments),
}

#[derive(Args, Debug)]
struct OutputArguments {
    /// Print `{"profile": ..., "projects": [...]}`, with nulls without an active profile.
    #[arg(long)]
    json: bool,
}

#[derive(Args, Debug)]
struct SetArguments {
    #[arg(
        value_name = "PROJECT",
        trailing_var_arg = true,
        allow_hyphen_values = true
    )]
    projects: Vec<String>,
    #[command(flatten)]
    output: OutputArguments,
}

pub async fn run(arguments: &Arguments, projects: &ProjectClient) -> anyhow::Result<String> {
    match &arguments.command {
        Command::Show(output) => render(&projects.get_default_scope().await?, output.json),
        Command::Set(_) | Command::Clear(_) => Err(anyhow::anyhow!(SCOPE_OWNER_HINT)),
    }
}

fn render(scope: &DefaultProjectScope, json: bool) -> anyhow::Result<String> {
    let profile = match scope {
        DefaultProjectScope::Unset => None,
        DefaultProjectScope::Profile { name, .. } => Some(name.as_str()),
    };
    if json {
        let projects = scope
            .projects()
            .map(|scope| scope.iter().map(ToString::to_string).collect::<Vec<_>>());
        return Ok(serde_json::to_string_pretty(
            &serde_json::json!({ "profile": profile, "projects": projects }),
        )?);
    }
    Ok(match (profile, scope.projects()) {
        (None, _) => {
            "No mimux profile is active; task lists cover every active project.".to_owned()
        }
        (Some(profile), None) => format!(
            "The active mimux profile {profile} shows no projects; task lists cover every active project."
        ),
        (Some(profile), Some(projects)) => {
            format!("Default project scope, from the mimux profile {profile}: {projects}")
        }
    })
}
