use anyhow::Context as _;
use clap::{Args, Subcommand};
use pwf_client::{
    pb::{CreateTaskBody, CreateTaskRequest, RenderTaskShorthandRequest, create_task_request},
    task::TaskClient,
};
use pwf_models::{
    project::ProjectSelector,
    settings::UserSettings,
    task::{TagInput, TaskBody, TaskGroupPath, TaskTags, TaskTitle},
};

use super::{
    EffortChoice, PriorityChoice,
    blocked_by_input::{self, BlockedByInput},
    render::{TITLE_NORMALIZED_NOTICE, TaskMutationAction, content, render_mutation},
    task_title,
};
use crate::{console::Console, project::resolve::ResolvedProject};

#[derive(Args, Debug)]
#[command(
    args_conflicts_with_subcommands = true,
    after_long_help = "Examples:\n  pwf task add PWF \"Fix task rendering / preserve headings /d tests pass\"\n  pwf task add PWF \"Fix task rendering\" --body \"$(cat draft.md)\"\n  pwf task add PWF \"Empty draft\" --body ''\n  pwf task add PWF \"Fix task rendering / preserve headings\" --dry-run --json"
)]
pub struct Arguments {
    #[command(subcommand)]
    command: Option<Command>,
    #[command(flatten)]
    direct: DirectArguments,
}

#[derive(Subcommand, Debug)]
enum Command {
    /// Create a task whose title and body come from a Markdown file
    FromFile(super::add_from_file::Arguments),
}

#[derive(Args, Debug)]
struct DirectArguments {
    /// Managed project ID or name
    #[arg(
        value_name = "PROJECT",
        value_parser = crate::project::parse_project_selector,
        required = true
    )]
    project: Option<ProjectSelector>,
    /// Title when --body is supplied; otherwise shorthand: title, then items after `/` and section
    /// markers. See `pwf task sections`.
    #[arg(value_name = "TITLE_OR_SHORTHAND")]
    input: Vec<String>,
    /// Verbatim Markdown body; positional text supplies the title. An empty value creates an empty
    /// body.
    #[arg(
        long,
        value_name = "MARKDOWN",
        requires = "input",
        allow_hyphen_values = true
    )]
    body: Option<String>,
    /// Blocked-by task ID or [[ID]]; repeat or comma-separate for several
    #[arg(short = 'b', long)]
    blocked_by: Vec<BlockedByInput>,
    /// Discovery tag; repeat or comma-separate for several. Input accepts `snake_case` or
    /// kebab-case
    #[arg(short = 't', long, allow_hyphen_values = true)]
    tag: Vec<TagInput>,
    /// Effort/complexity tier.
    #[arg(short = 'e', long, value_enum)]
    effort: Option<EffortChoice>,
    /// Scheduling priority tier.
    #[arg(short = 'p', long, value_enum)]
    priority: Option<PriorityChoice>,
    /// Put the task in this group, creating missing groups along a `parent/child` path.
    #[arg(long, value_name = "PATH")]
    group: Option<TaskGroupPath>,
    #[command(flatten)]
    fold_choice: super::FoldChoiceArguments,
    #[command(flatten)]
    request_id: super::RequestIdArguments,
    /// Print the task as one JSON object shaped like `pwf task get --long=json`. A created task
    /// adds `created_groups`, the group paths its creation added; a dry run has a null `id`.
    #[arg(long)]
    json: bool,
    /// Show the title, Markdown body, and metadata the task would get, without creating it. The
    /// project must be active; blockers and groups are not checked.
    #[arg(long, conflicts_with = "request_id")]
    dry_run: bool,
}

impl Arguments {
    /// Only the summary of a created task uses settings; JSON and dry runs do not.
    pub(super) fn needs_settings(&self) -> bool {
        self.command.is_some() || !(self.direct.json || self.direct.dry_run)
    }
}

pub(super) async fn run(
    arguments: &Arguments,
    console: Console,
    settings: &UserSettings,
    client: &TaskClient,
    projects: &pwf_client::project::ProjectClient,
) -> Result<String, crate::error::Error> {
    match arguments.command.as_ref() {
        Some(Command::FromFile(arguments)) => {
            super::add_from_file::run(arguments, console, settings, client, projects).await
        }
        None => run_direct(&arguments.direct, console, settings, client, projects).await,
    }
}

async fn run_direct(
    arguments: &DirectArguments,
    console: Console,
    settings: &UserSettings,
    client: &TaskClient,
    projects: &pwf_client::project::ProjectClient,
) -> Result<String, crate::error::Error> {
    let (content, title_normalized) = request_content(arguments)?;
    let project = arguments
        .project
        .as_ref()
        .context("direct task creation requires a project")?;
    let project = crate::project::resolve::resolve_project(project, projects).await?;
    if arguments.dry_run {
        let preview = preview(arguments, content, project, client).await?;
        if title_normalized {
            eprintln!("{TITLE_NORMALIZED_NOTICE}");
        }
        return if arguments.json {
            content::json_preview(&preview).map_err(Into::into)
        } else {
            Ok(content::rich_preview(
                &preview,
                console.color(),
                console.stdout_columns(),
            ))
        };
    }
    let added = client
        .create_task(CreateTaskRequest {
            project_id: project.id.to_string(),
            content: Some(content),
            blocked_by: blocked_by_input::collect(&arguments.blocked_by)
                .map_or_default(|values| values.iter().map(ToString::to_string).collect()),
            effort: arguments
                .effort
                .map(|effort| super::edit::wire_effort(effort) as i32),
            tags: TaskTags::from_inputs(&arguments.tag)
                .map_or_default(|tags| tags.iter().map(ToString::to_string).collect()),
            priority: arguments
                .priority
                .map(|priority| super::edit::wire_priority(priority) as i32),
            request_id: Some(arguments.request_id.resolve()?),
            group: arguments.group.as_ref().map(ToString::to_string),
            fold_choice: arguments.fold_choice.wire(),
        })
        .await?;
    if title_normalized {
        eprintln!("{TITLE_NORMALIZED_NOTICE}");
    }
    if arguments.json {
        return created_json(&added.id, &added.created_groups, client, projects)
            .await
            .map_err(Into::into);
    }
    render_mutation(
        TaskMutationAction::Added,
        &added.id,
        added.task.as_ref(),
        settings,
        console.color(),
    )
    .map(|output| super::with_created_groups(output, &added.created_groups))
    .map_err(Into::into)
}

/// Describes the task the arguments would create; only shorthand needs the server's preset.
async fn preview(
    arguments: &DirectArguments,
    content: create_task_request::Content,
    project: ResolvedProject,
    client: &TaskClient,
) -> anyhow::Result<content::TaskPreview> {
    let (title, body) = match content {
        create_task_request::Content::Body(CreateTaskBody { title, body }) => {
            (TaskTitle::try_new(title)?, TaskBody::new(body))
        }
        create_task_request::Content::Shorthand(shorthand) => {
            let rendered = client
                .render_task_shorthand(RenderTaskShorthandRequest {
                    project_id: project.id.to_string(),
                    shorthand,
                })
                .await
                .map_err(crate::rpc_error)?;
            let title = TaskTitle::try_new(rendered.title)
                .context("pwf-server rendered an invalid task title")?;
            (title, TaskBody::new(rendered.body))
        }
    };
    Ok(content::TaskPreview {
        project_id: project.id,
        project_title: project.title,
        title,
        body,
        tags: TaskTags::from_inputs(&arguments.tag),
        effort: arguments.effort.map(Into::into),
        priority: arguments.priority.map(Into::into),
        blocked_by: blocked_by_input::collect(&arguments.blocked_by),
        grouping: content::TaskGrouping {
            group: arguments.group.as_ref().map(ToString::to_string),
            fold_choice: arguments.fold_choice.wire(),
        },
    })
}

/// Reads the created task back so its JSON matches `pwf task get --long=json`.
async fn created_json(
    id: &str,
    created_groups: &[String],
    client: &TaskClient,
    projects: &pwf_client::project::ProjectClient,
) -> anyhow::Result<String> {
    // The task exists, so a failed read must not report that the server wrote nothing.
    let (task, project, grouping, claim) =
        match super::get::read_json_task(id, client, projects).await {
            Ok(parts) => parts,
            Err(error) => anyhow::bail!("Added task {id}, but reading it back failed: {error:#}"),
        };
    content::json_created(&task, project, &grouping, claim.as_ref(), created_groups)
}

fn request_content(
    arguments: &DirectArguments,
) -> anyhow::Result<(create_task_request::Content, bool)> {
    let input = arguments.input.join(" ");
    if let Some(body) = arguments.body.as_ref() {
        let (title, normalized) = task_title(&input)?;
        return Ok((
            create_task_request::Content::Body(CreateTaskBody {
                title: title.to_string(),
                body: body.clone(),
            }),
            normalized,
        ));
    }
    if input.trim().is_empty() {
        return Err(anyhow::anyhow!(
            "Use shorthand: pwf task add <project> \"<shorthand>\"\nOr Markdown: pwf task add <project> \"<title>\" --body \"<markdown>\"\nRun `pwf task sections <project>` to see the section markers."
        ));
    }
    Ok((create_task_request::Content::Shorthand(input), false))
}
