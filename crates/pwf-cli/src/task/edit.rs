use clap::{ArgGroup, Args};
use pwf_client::{
    pb::{
        self, AppendTaskBody, ClearField, ReplaceTaskBody, StringCollectionEdit, TaskContentEdit,
        UpdateTaskRequest, effort_edit, priority_edit, task_content_edit,
    },
    task::TaskClient,
};
use pwf_models::{
    settings::UserSettings,
    task::{TagInput, TaskGroupPath, TaskReport, TaskTags, TaskTitle},
};

use super::{
    EffortChoice, PriorityChoice,
    batch::Identifiers,
    blocked_by_input::{self, BlockedByInput},
    render::{TITLE_NORMALIZED_NOTICE, TaskMutationAction, render_mutation},
    task_title,
};
use crate::{console::Console, edit::string_collection_edit};

pub(super) const EDIT: &str = "task_edit";

#[derive(Args, Debug)]
#[command(
    group(ArgGroup::new(EDIT).required(true).multiple(true)),
    after_long_help = "Examples:\n  pwf task edit PWF-0001 --body \"$(cat draft.md)\"\n  pwf task edit PWF-0001 --title \"New title\" --body \"# New body\"\n  pwf task edit PWF-0001 --body ''\n  pwf task edit PWF-0001 --append-body \"another goal /d tests pass\""
)]
pub struct Arguments {
    #[command(flatten)]
    pub(crate) identifier: Identifiers,
    /// Replace only the body with verbatim Markdown; combine with --title to rename. An empty
    /// value clears the body.
    #[arg(long, value_name = "MARKDOWN", group = EDIT, conflicts_with_all = ["replace_body", "append_body"], allow_hyphen_values = true)]
    pub(crate) body: Option<String>,
    /// Replace the title and body with shorthand; leading text becomes the title. See `pwf task
    /// sections`.
    #[arg(long, group = EDIT, conflicts_with_all = ["title", "append_body"])]
    pub(crate) replace_body: Option<String>,
    /// Replace the title. The normalized title cannot exceed 200 characters.
    #[arg(long, group = EDIT)]
    pub(crate) title: Option<String>,
    /// Append shorthand items to their sections; leading text joins the bullets above the first
    /// heading.
    #[arg(short = 'a', long, group = EDIT)]
    pub(crate) append_body: Option<String>,
    #[command(flatten)]
    blocked_by: BlockedByEdits,
    #[command(flatten)]
    tags: TagEdits,
    #[command(flatten)]
    effort: EffortEdit,
    #[command(flatten)]
    priority: PriorityEdit,
    #[command(flatten)]
    group: GroupEdit,
    #[command(flatten)]
    fold_choice: super::FoldChoiceEdit,
    /// Replace a done or cancelled task's report.
    #[arg(short = 'r', long, group = EDIT)]
    report: Option<String>,
    /// Replace a done or cancelled task's commit range(s) (repeat or comma-separate).
    #[arg(long, group = EDIT)]
    commits: Vec<String>,
    #[command(flatten)]
    request_id: super::RequestIdArguments,
}

#[derive(Args, Debug)]
struct BlockedByEdits {
    /// Append a blocked-by task ID or [[ID]]; repeat or comma-separate for several.
    #[arg(short = 'b', long, group = EDIT)]
    add_blocked_by: Vec<BlockedByInput>,
    /// Remove every blocked-by task before applying `--add-blocked-by` values.
    #[arg(long, group = EDIT)]
    remove_blocked_by: bool,
}

impl BlockedByEdits {
    fn edit(&self) -> Option<StringCollectionEdit> {
        string_collection_edit(
            blocked_by_input::collect(&self.add_blocked_by)
                .map_or_default(|values| values.iter().map(ToString::to_string).collect()),
            self.remove_blocked_by,
        )
    }
}

#[derive(Args, Debug)]
struct TagEdits {
    /// Append a discovery tag; repeat or comma-separate for several.
    #[arg(short = 't', long, group = EDIT, allow_hyphen_values = true)]
    add_tag: Vec<TagInput>,
    /// Remove every tag before applying `--add-tag` values.
    #[arg(long, group = EDIT)]
    remove_tags: bool,
}

impl TagEdits {
    fn edit(&self) -> Option<StringCollectionEdit> {
        string_collection_edit(
            TaskTags::from_inputs(&self.add_tag)
                .map_or_default(|tags| tags.iter().map(ToString::to_string).collect()),
            self.remove_tags,
        )
    }
}

#[derive(Args, Debug)]
#[group(multiple = false)]
struct EffortEdit {
    /// Replace the effort tier.
    #[arg(short = 'e', long, value_enum, group = EDIT)]
    effort: Option<EffortChoice>,
    /// Remove the effort tier.
    #[arg(long, group = EDIT)]
    remove_effort: bool,
}

impl EffortEdit {
    fn edit(&self) -> Option<pb::EffortEdit> {
        self.effort.map_or_else(
            || {
                self.remove_effort.then_some(pb::EffortEdit {
                    operation: Some(effort_edit::Operation::Clear(ClearField {})),
                })
            },
            |effort| {
                Some(pb::EffortEdit {
                    operation: Some(effort_edit::Operation::Set(wire_effort(effort) as i32)),
                })
            },
        )
    }
}

#[derive(Args, Debug)]
#[group(multiple = false)]
struct GroupEdit {
    /// Move the task into this group, creating missing groups along a `parent/child` path.
    #[arg(long, value_name = "PATH", group = EDIT)]
    group: Option<TaskGroupPath>,
    /// Remove the task from its group.
    #[arg(long, group = EDIT)]
    no_group: bool,
}

impl GroupEdit {
    fn edit(&self) -> Option<pb::StringPatchField> {
        let operation = match &self.group {
            Some(path) => pb::string_patch_field::Operation::Set(path.to_string()),
            None if self.no_group => pb::string_patch_field::Operation::Clear(ClearField {}),
            None => return None,
        };
        Some(pb::StringPatchField {
            operation: Some(operation),
        })
    }
}

#[derive(Args, Debug)]
#[group(multiple = false)]
struct PriorityEdit {
    /// Replace the priority tier.
    #[arg(short = 'p', long, value_enum, group = EDIT)]
    priority: Option<PriorityChoice>,
    /// Remove the priority tier.
    #[arg(long, group = EDIT)]
    remove_priority: bool,
}

impl PriorityEdit {
    fn edit(&self) -> Option<pb::PriorityEdit> {
        self.priority.map_or_else(
            || {
                self.remove_priority.then_some(pb::PriorityEdit {
                    operation: Some(priority_edit::Operation::Clear(ClearField {})),
                })
            },
            |priority| {
                Some(pb::PriorityEdit {
                    operation: Some(priority_edit::Operation::Set(wire_priority(priority) as i32)),
                })
            },
        )
    }
}

pub(super) async fn run(
    arguments: &Arguments,
    console: Console,
    settings: &UserSettings,
    client: &TaskClient,
) -> anyhow::Result<String> {
    if arguments.identifier.ids().len() > 1 && arguments.request_id.request_id.is_some() {
        anyhow::bail!("--request-id requires a single task ID; omit it to edit multiple tasks");
    }
    super::batch::run(arguments.identifier.ids(), async |id| {
        run_one(arguments, id, console, settings, client).await
    })
    .await
}

async fn run_one(
    arguments: &Arguments,
    id: &pwf_models::task::TaskId,
    console: Console,
    settings: &UserSettings,
    client: &TaskClient,
) -> anyhow::Result<String> {
    let (title, title_normalized) = arguments
        .title
        .as_deref()
        .map(task_title)
        .transpose()?
        .map_or((None, false), |(title, normalized)| {
            (Some(title), normalized)
        });
    let content = content_edit(arguments, title.as_ref())?;
    let request = UpdateTaskRequest {
        id: id.to_string(),
        content,
        blocked_by: arguments.blocked_by.edit(),
        effort: arguments.effort.edit(),
        tags: arguments.tags.edit(),
        priority: arguments.priority.edit(),
        report: arguments
            .report
            .as_deref()
            .map(str::parse::<TaskReport>)
            .transpose()
            .map_err(|error| anyhow::anyhow!(error.to_string()))?
            .map(|report| report.to_string()),
        commits: arguments.commits.clone(),
        expected_revision: None,
        group: arguments.group.edit(),
        fold_choice: arguments.fold_choice.wire(),
        request_id: Some(arguments.request_id.resolve()?),
    };
    let result = client
        .update_task(request)
        .await
        .map_err(crate::rpc_error)?;
    if title_normalized {
        eprintln!("{TITLE_NORMALIZED_NOTICE}");
    }
    render_mutation(
        TaskMutationAction::Edited,
        id.as_ref(),
        result.task.as_ref(),
        settings,
        console.color(),
    )
    .map(|output| super::with_created_groups(output, &result.created_groups))
}

fn content_edit(
    arguments: &Arguments,
    title: Option<&TaskTitle>,
) -> anyhow::Result<Option<TaskContentEdit>> {
    let content = if let Some(body) = arguments.body.as_ref() {
        task_content_edit::Content::Body(ReplaceTaskBody {
            title: title.map(ToString::to_string),
            body: body.clone(),
        })
    } else if let Some(body) = arguments.replace_body.as_ref() {
        task_content_edit::Content::Replace(body.clone())
    } else if let Some(body) = arguments.append_body.as_ref() {
        if body.trim().is_empty() {
            return Err(anyhow::anyhow!("--append-body cannot be empty."));
        }
        task_content_edit::Content::Append(AppendTaskBody {
            title: title.map(ToString::to_string),
            body: body.clone(),
        })
    } else if let Some(title) = title {
        task_content_edit::Content::Title(title.to_string())
    } else {
        return Ok(None);
    };
    Ok(Some(TaskContentEdit {
        content: Some(content),
    }))
}

pub(super) fn wire_effort(value: EffortChoice) -> pb::EffortTier {
    match value {
        EffortChoice::Low => pb::EffortTier::Low,
        EffortChoice::Medium => pb::EffortTier::Medium,
        EffortChoice::High => pb::EffortTier::High,
        EffortChoice::Highest => pb::EffortTier::Highest,
    }
}

pub(super) fn wire_priority(value: PriorityChoice) -> pb::PriorityTier {
    match value {
        PriorityChoice::Low => pb::PriorityTier::Low,
        PriorityChoice::Medium => pb::PriorityTier::Medium,
        PriorityChoice::High => pb::PriorityTier::High,
        PriorityChoice::Highest => pb::PriorityTier::Highest,
    }
}
