use clap::{Args, FromArgMatches, Subcommand};
use pwf_client::{
    pb::TaskStatusFilter,
    project::ProjectClient,
    task::{TaskClient, TaskDag},
};
use pwf_models::{
    change::RequestId,
    settings::UserSettings,
    task::{EffortTier, PriorityTier, TaskId, TaskTitle},
};

use crate::console::Console;

mod activate;
mod add;
mod add_from_file;
mod backlog;
mod batch;
mod blocked_by_input;
mod cancel;
mod clone;
mod dag;
mod done;
mod edit;
mod get;
mod land;
mod list;
mod query;
mod remove;
mod render;
pub mod route;
mod sections;
pub mod session;
mod watch;

/// Renders the default task-DAG view for the Criterion benchmark.
#[doc(hidden)]
#[must_use]
pub fn benchmark_dag_render(task_dag: TaskDag, color_on: bool) -> String {
    dag::render(task_dag, color_on)
}

/// Prepares the default task-DAG view for allocation measurement.
#[doc(hidden)]
pub fn benchmark_dag_render_prepare(task_dag: TaskDag, color_on: bool) {
    dag::benchmark_prepare(task_dag, color_on);
}

#[derive(Args, Debug)]
#[group(required = true)]
struct TaskIdentifierArguments {
    /// Task id (bare positional; `--id` also accepted). E.g. `PWF-0001`, `cfg57`.
    #[arg(value_name = "ID")]
    task_id_positional: Option<String>,
    #[arg(value_name = "NUMBER", hide = true, requires = "task_id_positional")]
    task_id_number: Option<String>,
    #[arg(long = "id", value_name = "ID", conflicts_with = "task_id_positional")]
    task_id_flag: Option<TaskId>,
}

#[derive(Args, Debug)]
pub(crate) struct RequestIdArguments {
    /// Apply this change at most once: rerunning with the same ID returns the first result
    /// instead of applying it again. Defaults to a new random ID.
    #[arg(long, value_name = "ID")]
    request_id: Option<RequestId>,
}

impl RequestIdArguments {
    fn resolve(&self) -> anyhow::Result<String> {
        self.request_id
            .clone()
            .map_or_else(pwf_client::generate_request_id, Ok)
            .map(RequestId::into_inner)
            .map_err(anyhow::Error::new)
    }
}

/// Chooses how a blocked task appears in folded lists; without either flag it folds until
/// classified.
#[derive(Args, Debug)]
#[group(multiple = false)]
struct FoldChoiceArguments {
    /// Fold this task under its first unresolved blocker in task lists.
    #[arg(long)]
    followup: bool,
    /// Keep this task as its own list row even while a blocker is unresolved.
    #[arg(long)]
    independent: bool,
}

/// The same choice as [`FoldChoiceArguments`], counted as an edit.
#[derive(Args, Debug)]
#[group(multiple = false)]
struct FoldChoiceEdit {
    /// Fold this task under its first unresolved blocker in task lists.
    #[arg(long, group = edit::EDIT)]
    followup: bool,
    /// Keep this task as its own list row even while a blocker is unresolved.
    #[arg(long, group = edit::EDIT)]
    independent: bool,
}

fn fold_choice(followup: bool, independent: bool) -> Option<pwf_client::pb::TaskFoldChoice> {
    if followup {
        Some(pwf_client::pb::TaskFoldChoice::Followup)
    } else if independent {
        Some(pwf_client::pb::TaskFoldChoice::Independent)
    } else {
        None
    }
}

impl FoldChoiceArguments {
    fn wire(&self) -> Option<i32> {
        fold_choice(self.followup, self.independent).map(|choice| choice as i32)
    }
}

impl FoldChoiceEdit {
    fn wire(&self) -> Option<i32> {
        fold_choice(self.followup, self.independent).map(|choice| choice as i32)
    }
}

/// Appends one line per group a mutation created on the way to the requested path.
fn with_created_groups(mut output: String, created: &[String]) -> String {
    for group in created {
        output.push_str("\nCreated group: ");
        output.push_str(group);
    }
    output
}

#[derive(Debug)]
pub(crate) struct Identifier {
    task_id: TaskId,
}

impl Identifier {
    fn id(&self) -> &TaskId {
        &self.task_id
    }
}

impl TryFrom<TaskIdentifierArguments> for Identifier {
    type Error = clap::Error;

    fn try_from(arguments: TaskIdentifierArguments) -> Result<Self, Self::Error> {
        parse_identifier_arguments(
            arguments.task_id_positional,
            arguments.task_id_number,
            arguments.task_id_flag,
        )
        .map(|task_id| Self { task_id })
    }
}

fn parse_identifier_arguments<ParsedIdentifier>(
    positional: Option<String>,
    number: Option<String>,
    flag: Option<ParsedIdentifier>,
) -> Result<ParsedIdentifier, clap::Error>
where
    ParsedIdentifier: std::str::FromStr,
    ParsedIdentifier::Err: std::fmt::Display,
{
    let positional = match (positional, number) {
        (Some(task_id), Some(number)) => Some(format!("{task_id}-{number}")),
        (Some(task_id), None) => Some(task_id),
        (None, None) => None,
        (None, Some(_)) => {
            return Err(clap::Error::raw(
                clap::error::ErrorKind::MissingRequiredArgument,
                "a split task ID number requires its project code",
            ));
        }
    }
    .map(|task_id| {
        task_id.parse::<ParsedIdentifier>().map_err(|error| {
            clap::Error::raw(
                clap::error::ErrorKind::ValueValidation,
                format!("invalid value '{task_id}' for '[ID]': {error}"),
            )
        })
    })
    .transpose()?;

    match (positional, flag) {
        (Some(_), Some(_)) => Err(clap::Error::raw(
            clap::error::ErrorKind::ArgumentConflict,
            "a task ID cannot be supplied by both position and --id",
        )),
        (Some(task_id), None) | (None, Some(task_id)) => Ok(task_id),
        (None, None) => Err(clap::Error::raw(
            clap::error::ErrorKind::MissingRequiredArgument,
            "a task ID is required",
        )),
    }
}

impl FromArgMatches for Identifier {
    fn from_arg_matches(matches: &clap::ArgMatches) -> Result<Self, clap::Error> {
        TaskIdentifierArguments::from_arg_matches(matches)?.try_into()
    }

    fn update_from_arg_matches(&mut self, matches: &clap::ArgMatches) -> Result<(), clap::Error> {
        *self = Self::from_arg_matches(matches)?;
        Ok(())
    }
}

impl Args for Identifier {
    fn group_id() -> Option<clap::Id> {
        TaskIdentifierArguments::group_id()
    }

    fn augment_args(command: clap::Command) -> clap::Command {
        TaskIdentifierArguments::augment_args(command)
    }

    fn augment_args_for_update(command: clap::Command) -> clap::Command {
        TaskIdentifierArguments::augment_args_for_update(command)
    }
}

#[derive(Debug, Clone, Copy, clap::ValueEnum)]
pub(crate) enum StatusChoice {
    Active,
    Backlog,
    Done,
    Cancelled,
    All,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub(crate) enum EffortChoice {
    Low,
    Medium,
    High,
    Highest,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub(crate) enum PriorityChoice {
    Low,
    Medium,
    High,
    Highest,
}

impl From<EffortChoice> for EffortTier {
    fn from(choice: EffortChoice) -> Self {
        match choice {
            EffortChoice::Low => Self::Low,
            EffortChoice::Medium => Self::Medium,
            EffortChoice::High => Self::High,
            EffortChoice::Highest => Self::Highest,
        }
    }
}

impl From<PriorityChoice> for PriorityTier {
    fn from(choice: PriorityChoice) -> Self {
        match choice {
            PriorityChoice::Low => Self::Low,
            PriorityChoice::Medium => Self::Medium,
            PriorityChoice::High => Self::High,
            PriorityChoice::Highest => Self::Highest,
        }
    }
}

impl StatusChoice {
    fn filter(self) -> TaskStatusFilter {
        match self {
            Self::Active => TaskStatusFilter::Active,
            Self::Backlog => TaskStatusFilter::Backlog,
            Self::Done => TaskStatusFilter::Done,
            Self::Cancelled => TaskStatusFilter::Cancelled,
            Self::All => TaskStatusFilter::All,
        }
    }
}

fn task_title(raw: &str) -> anyhow::Result<(TaskTitle, bool)> {
    if raw.trim().is_empty() {
        return Err(anyhow::anyhow!("Task title cannot be empty."));
    }
    let title = TaskTitle::try_new(raw).map_err(|error| anyhow::anyhow!(error.to_string()))?;
    let normalized = title.as_ref() != raw.trim();
    Ok((title, normalized))
}

#[derive(Subcommand, Debug)]
pub enum Command {
    /// Manages pwf tasks
    Task(TaskArguments),
    /// Dispatch an agent session into a project's cwd
    Session(session::Arguments),
    /// Show the snippets, agents, accounts, efforts, and defaults that `pwf session` accepts
    SessionOptions(session::options::Arguments),
    /// Internal word router behind bare `pwf <words...>`
    #[command(hide = true)]
    Route(route::Arguments),
}

impl Command {
    /// Fails before connecting when the command cannot run in this console.
    pub(crate) fn check_console(&self, console: Console) -> anyhow::Result<()> {
        match self {
            Self::Session(arguments) => Ok(arguments.ensure_task_ids_source(console)?),
            _ => Ok(()),
        }
    }

    pub(crate) fn needs_settings(&self, console: Console) -> bool {
        match self {
            Self::Task(TaskArguments {
                command: TaskCommand::Query(arguments),
            }) => arguments.format(console) == ContentFormat::Rich,
            Self::Task(TaskArguments {
                command: TaskCommand::Add(arguments),
            }) => arguments.needs_settings(),
            Self::Session(arguments) => arguments.opens_dispatcher(),
            _ => true,
        }
    }
}

#[derive(Args, Debug)]
pub struct TaskArguments {
    #[command(subcommand)]
    command: TaskCommand,
}

#[derive(Subcommand, Debug)]
enum TaskCommand {
    /// Add a task from shorthand, Markdown, or a Markdown file
    Add(Box<add::Arguments>),
    /// Copy a task into a new active task, optionally in another project.
    Clone(clone::Arguments),
    /// List tasks. `--all` lists everything
    #[command(alias = "ls")]
    List(list::Arguments),
    /// Mark a task done in its file
    Done(done::Arguments),
    /// Mark a task cancelled in its file
    Cancel(cancel::Arguments),
    /// Take verified tasks from their worktree to main and close them
    Land(land::Arguments),
    /// Defer an active task to backlog, hiding it from default lists
    Backlog(backlog::Arguments),
    /// Activate a task; closed tasks require confirmation to clear completion data
    Activate(activate::Arguments),
    /// Edit an active or backlogged task's content or metadata
    Edit(Box<edit::Arguments>),
    /// Show a task's full content
    #[command(alias = "g")]
    Get(get::Arguments),
    /// Fuzzy search task IDs, titles, and bodies
    Query(query::Arguments),
    /// Show a task's directed dependency graph
    Dag(dag::Arguments),
    /// Delete a task file
    Remove(remove::Arguments),
    /// Show the shorthand section markers and how each section renders
    Sections(sections::Arguments),
    /// Print task changes from every box as they happen, after replaying any requested history
    Watch(watch::Arguments),
}

pub async fn run(
    command: &Command,
    console: Console,
    settings: &UserSettings,
    client: &TaskClient,
    projects: &ProjectClient,
) -> Result<String, crate::error::Error> {
    let task_status_colors = settings.task_status_colors();
    let output = match command {
        Command::Task(arguments) => match &arguments.command {
            TaskCommand::Add(arguments) => {
                add::run(arguments, console, settings, client, projects).await?
            }
            TaskCommand::Clone(arguments) => {
                clone::run(arguments, console, settings, client, projects).await?
            }
            TaskCommand::List(arguments) => {
                list::run(arguments, console, settings, client, projects).await?
            }
            TaskCommand::Done(arguments) => done::run(arguments, console, settings, client).await?,
            TaskCommand::Cancel(arguments) => {
                cancel::run(arguments, console, settings, client).await?
            }
            TaskCommand::Land(arguments) => land::run(arguments, client, projects).await?,
            TaskCommand::Activate(arguments) => {
                activate::run(arguments, console, settings, client).await?
            }
            TaskCommand::Backlog(arguments) => {
                backlog::run(arguments, console, settings, client).await?
            }
            TaskCommand::Edit(arguments) => edit::run(arguments, console, settings, client).await?,
            TaskCommand::Get(arguments) => {
                get::run(arguments, console, settings, client, projects).await?
            }
            TaskCommand::Query(arguments) => {
                query::run(arguments, console, settings, client, projects).await?
            }
            TaskCommand::Dag(arguments) => {
                dag::run(arguments, console, task_status_colors, client).await?
            }
            TaskCommand::Remove(arguments) => {
                remove::run(arguments, console, settings, client).await?
            }
            TaskCommand::Sections(arguments) => sections::run(arguments, client, projects).await?,
            TaskCommand::Watch(arguments) => watch::run(arguments, client).await?,
        },
        Command::Session(arguments) => {
            session::run(arguments, console, settings.session(), client).await?
        }
        Command::SessionOptions(arguments) => {
            session::options::run(arguments, console, settings.session())?
        }
        Command::Route(arguments) => match route::resolve(arguments) {
            route::ResolvedCommand::List(arguments) => {
                list::run(&arguments, console, settings, client, projects).await?
            }
            route::ResolvedCommand::RejectUnsupportedTaskCreation => {
                return Err(anyhow::anyhow!("Use: pwf task add <project> \"<body>\"").into());
            }
        },
    };
    Ok(output)
}

#[derive(clap::ValueEnum, Clone, Copy, Debug, Eq, PartialEq)]
enum ContentFormat {
    Rich,
    Md,
    Json,
}

impl ContentFormat {
    fn for_console(console: Console) -> Self {
        if console.stdout_terminal() {
            Self::Rich
        } else {
            Self::Md
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ContentSelection {
    Automatic,
    Format(ContentFormat),
}

impl ContentSelection {
    fn parse(value: &str) -> Result<Self, String> {
        if value.is_empty() {
            return Ok(Self::Automatic);
        }
        <ContentFormat as clap::ValueEnum>::from_str(value, false).map(Self::Format)
    }

    fn resolve(self, console: Console) -> ContentFormat {
        match self {
            Self::Automatic => ContentFormat::for_console(console),
            Self::Format(format) => format,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::task_title;

    #[test]
    fn task_title_reports_whitespace_normalization_only() {
        for (raw, expected, normalized) in [
            ("  Fix The THING  ", "Fix The THING", false),
            ("time is 3:30pm", "time is 3:30pm", false),
            (
                "fix parser: handle colons",
                "fix parser: handle colons",
                false,
            ),
            ("Fix\n  #123; Parser", "Fix #123; Parser", true),
        ] {
            let (title, was_normalized) = task_title(raw).unwrap();
            assert_eq!(title.as_ref(), expected);
            assert_eq!(was_normalized, normalized);
        }
    }

    #[test]
    fn task_title_rejects_blank_machine_input() {
        assert!(task_title(" \t ").is_err());
    }
}
