use clap::{Args, FromArgMatches, Subcommand, ValueEnum};
use pwf_client::{
    pb::{GetTaskDagRequest, TaskDagMode},
    task::{TaskClient, TaskDag},
};
use pwf_models::settings::TaskStatusColors;

use super::{Identifier, StatusChoice};
use crate::console::Console;

mod artifact;
mod label;
mod output;

pub(super) fn render(task_dag: pwf_client::task::TaskDag, color_on: bool) -> String {
    output::render(task_dag, None, TaskStatusColors::default(), color_on)
}

pub(super) fn benchmark_prepare(task_dag: pwf_client::task::TaskDag, color_on: bool) {
    if color_on {
        drop(std::hint::black_box(output::prepare_colored(
            task_dag,
            None,
            TaskStatusColors::default(),
        )));
    } else {
        drop(std::hint::black_box(output::prepare(task_dag, None)));
    }
}

#[derive(Debug, Clone, Copy, Default, ValueEnum)]
enum ModeChoice {
    #[default]
    BlockedBy,
    Blocks,
    Full,
}

impl ModeChoice {
    const fn wire_value(self) -> TaskDagMode {
        match self {
            Self::BlockedBy => TaskDagMode::BlockedBy,
            Self::Blocks => TaskDagMode::Blocks,
            Self::Full => TaskDagMode::Full,
        }
    }
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum NodeFieldChoice {
    Title,
    Status,
}

/// Selects the graph query shared by the terminal graph and its artifacts.
#[derive(Args, Debug)]
struct DagQueryArguments {
    #[command(flatten)]
    identifier: Identifier,
    /// Limit traversal to N dependency edges from the selected task.
    #[arg(long, value_name = "N", value_parser = clap::builder::RangedU64ValueParser::<u32>::new().range(1..))]
    depth: Option<u32>,
    /// Select blockers, dependents, or both graph directions.
    #[arg(long, value_enum, default_value = "blocked-by")]
    mode: ModeChoice,
    /// Filter surrounding nodes by one lifecycle status.
    #[arg(long, value_enum, default_value = "all")]
    status: StatusChoice,
    /// Include one additional field in each task node.
    #[arg(long = "with", value_enum, value_name = "WITH")]
    node_field: Option<NodeFieldChoice>,
}

impl DagQueryArguments {
    fn request(&self) -> GetTaskDagRequest {
        GetTaskDagRequest {
            id: self.identifier.id().to_string(),
            depth: self.depth,
            status: self.status.filter() as i32,
            mode: self.mode.wire_value() as i32,
        }
    }

    const fn node_field(&self) -> Option<NodeFieldChoice> {
        self.node_field
    }

    async fn fetch(&self, client: &TaskClient) -> anyhow::Result<TaskDag> {
        client
            .get_task_dag(self.request())
            .await
            .map_err(crate::rpc_error)
    }
}

#[derive(Subcommand, Debug)]
enum DagCommand {
    /// Write the dependency graph as an Excalidraw scene
    Artifact(artifact::Arguments),
}

/// Shows the terminal graph for a task, or runs a graph noun such as `artifact`.
///
/// The query arguments and the nouns share one command level, so `Args` and `FromArgMatches`
/// are written by hand: a derived `Option<DagCommand>` beside a flattened [`Identifier`] would
/// still parse the identifier when a noun is chosen and fail with "a task ID is required".
#[derive(Debug)]
pub struct Arguments {
    choice: DagChoice,
}

#[derive(Debug)]
enum DagChoice {
    Graph(DagQueryArguments),
    Noun(DagCommand),
}

impl Arguments {
    fn configure(command: clap::Command) -> clap::Command {
        command
            .args_conflicts_with_subcommands(true)
            .subcommand_negates_reqs(true)
            .subcommand_required(false)
            .disable_help_subcommand(true)
    }
}

impl FromArgMatches for Arguments {
    fn from_arg_matches(matches: &clap::ArgMatches) -> Result<Self, clap::Error> {
        let choice = if matches.subcommand().is_some() {
            DagCommand::from_arg_matches(matches).map(DagChoice::Noun)
        } else {
            DagQueryArguments::from_arg_matches(matches).map(DagChoice::Graph)
        }?;
        Ok(Self { choice })
    }

    fn update_from_arg_matches(&mut self, matches: &clap::ArgMatches) -> Result<(), clap::Error> {
        *self = Self::from_arg_matches(matches)?;
        Ok(())
    }
}

impl Args for Arguments {
    fn augment_args(command: clap::Command) -> clap::Command {
        Self::configure(DagCommand::augment_subcommands(
            DagQueryArguments::augment_args(command),
        ))
    }

    fn augment_args_for_update(command: clap::Command) -> clap::Command {
        Self::configure(DagCommand::augment_subcommands_for_update(
            DagQueryArguments::augment_args_for_update(command),
        ))
    }
}

pub(super) async fn run(
    arguments: &Arguments,
    console: Console,
    task_status_colors: TaskStatusColors,
    client: &TaskClient,
) -> anyhow::Result<String> {
    match &arguments.choice {
        DagChoice::Graph(query) => {
            let task_dag = query.fetch(client).await?;
            Ok(output::render(
                task_dag,
                query.node_field(),
                task_status_colors,
                console.color(),
            ))
        }
        DagChoice::Noun(DagCommand::Artifact(arguments)) => {
            artifact::run(arguments, task_status_colors, client).await
        }
    }
}
