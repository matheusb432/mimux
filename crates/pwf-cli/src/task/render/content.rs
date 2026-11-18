use std::fmt::Write as _;

use pwf_client::pb;
use pwf_models::{
    project::ProjectId,
    settings::{TaskBodyLinesMax, UserSettings},
    task::{
        BlockedBy, EffortTier, PriorityTier, Task, TaskBody, TaskStatus, TaskTags, TaskTimestamp,
        TaskTitle,
    },
};
use serde::Serialize;

use crate::render::{Field, render_fields};

/// One task as JSON; `id` is null only for a task that does not exist yet.
#[derive(Serialize)]
struct TaskOutput<'a> {
    id: Option<&'a str>,
    project: String,
    title: &'a str,
    status: &'a str,
    created: Option<String>,
    completed: Option<String>,
    commits: Option<String>,
    tags: Option<Vec<String>>,
    effort: Option<&'a str>,
    priority: Option<&'a str>,
    blocked_by: Option<Vec<String>>,
    #[serde(flatten)]
    grouping: GroupingOutput<'a>,
    claim: Option<ClaimOutput<'a>>,
    body: &'a str,
}

/// The live claim of a running task; `claim` is null when no agent is executing it.
#[derive(Serialize)]
struct ClaimOutput<'a> {
    agent: &'a str,
    box_name: Option<&'a str>,
    session_id: Option<&'a str>,
    conversation_id: Option<&'a str>,
    claimed_at: &'a str,
}

impl<'a> From<&'a pb::TaskClaim> for ClaimOutput<'a> {
    fn from(claim: &'a pb::TaskClaim) -> Self {
        Self {
            agent: &claim.agent,
            box_name: claim.box_name.as_deref(),
            session_id: claim.session_id.as_deref(),
            conversation_id: claim.conversation_id.as_deref(),
            claimed_at: &claim.claimed_at,
        }
    }
}

/// Each task's group and fold choice; `followup` is null until the task is classified.
#[derive(Serialize)]
struct GroupingOutput<'a> {
    group: Option<&'a str>,
    followup: Option<bool>,
}

/// A task's group and fold choice as `GetTaskRecord` reports them.
pub(in crate::task) struct TaskGrouping {
    pub(in crate::task) group: Option<String>,
    pub(in crate::task) fold_choice: Option<i32>,
}

impl TaskGrouping {
    fn output(&self) -> GroupingOutput<'_> {
        GroupingOutput {
            group: self.group.as_deref(),
            followup: followup(self.fold_choice),
        }
    }
}

pub(in crate::task) fn json(
    task: &Task,
    project: String,
    grouping: &TaskGrouping,
    claim: Option<&pb::TaskClaim>,
) -> anyhow::Result<String> {
    serde_json::to_string_pretty(&json_output(task, project, grouping, claim)).map_err(Into::into)
}

/// Writes a task as [`json`] does, with the group paths creating it added.
pub(in crate::task) fn json_created(
    task: &Task,
    project: String,
    grouping: &TaskGrouping,
    claim: Option<&pb::TaskClaim>,
    created_groups: &[String],
) -> anyhow::Result<String> {
    #[derive(Serialize)]
    struct CreatedTaskOutput<'a> {
        #[serde(flatten)]
        task: TaskOutput<'a>,
        created_groups: &'a [String],
    }
    serde_json::to_string_pretty(&CreatedTaskOutput {
        task: json_output(task, project, grouping, claim),
        created_groups,
    })
    .map_err(Into::into)
}

pub(in crate::task) fn json_batch(
    tasks: &[(Task, String, TaskGrouping, Option<pb::TaskClaim>)],
) -> anyhow::Result<String> {
    let output: Vec<_> = tasks
        .iter()
        .map(|(task, project, grouping, claim)| {
            json_output(task, project.clone(), grouping, claim.as_ref())
        })
        .collect();
    serde_json::to_string_pretty(&output).map_err(Into::into)
}

fn json_output<'a>(
    task: &'a Task,
    project: String,
    grouping: &'a TaskGrouping,
    claim: Option<&'a pb::TaskClaim>,
) -> TaskOutput<'a> {
    TaskOutput {
        id: Some(task.id.as_ref()),
        project,
        title: task.title.as_ref(),
        status: task.status.as_str(),
        created: task.created_at.map(|time| time.date().to_string()),
        completed: task.completed_at.map(|time| time.date().to_string()),
        commits: task.commits.as_ref().map(ToString::to_string),
        tags: task
            .tags
            .as_ref()
            .map(|tags| tags.iter().map(ToString::to_string).collect()),
        effort: task.effort.as_ref().map(AsRef::as_ref),
        priority: task.priority.as_ref().map(AsRef::as_ref),
        blocked_by: task
            .blocked_by
            .as_ref()
            .map(|ids| ids.iter().map(ToString::to_string).collect()),
        grouping: grouping.output(),
        claim: claim.map(ClaimOutput::from),
        body: task.body.as_ref().trim(),
    }
}

/// A task that `pwf task add --dry-run` describes without creating it, so it has no ID,
/// timestamps, or claim.
pub(in crate::task) struct TaskPreview {
    pub(in crate::task) project_id: ProjectId,
    pub(in crate::task) project_title: String,
    pub(in crate::task) title: TaskTitle,
    pub(in crate::task) body: TaskBody,
    pub(in crate::task) tags: Option<TaskTags>,
    pub(in crate::task) effort: Option<EffortTier>,
    pub(in crate::task) priority: Option<PriorityTier>,
    pub(in crate::task) blocked_by: Option<BlockedBy>,
    pub(in crate::task) grouping: TaskGrouping,
}

/// Writes the preview in the shape of [`json`], with a null `id` and `active` status.
pub(in crate::task) fn json_preview(preview: &TaskPreview) -> anyhow::Result<String> {
    serde_json::to_string_pretty(&TaskOutput {
        id: None,
        project: preview.project_title.clone(),
        title: preview.title.as_ref(),
        status: TaskStatus::Active.as_str(),
        created: None,
        completed: None,
        commits: None,
        tags: preview
            .tags
            .as_ref()
            .map(|tags| tags.iter().map(ToString::to_string).collect()),
        effort: preview.effort.as_ref().map(AsRef::as_ref),
        priority: preview.priority.as_ref().map(AsRef::as_ref),
        blocked_by: preview
            .blocked_by
            .as_ref()
            .map(|ids| ids.iter().map(ToString::to_string).collect()),
        grouping: preview.grouping.output(),
        claim: None,
        body: preview.body.as_ref().trim(),
    })
    .map_err(Into::into)
}

/// Shows the preview's title, the project and metadata it would get, and its body.
pub(in crate::task) fn rich_preview(
    preview: &TaskPreview,
    color: bool,
    columns: Option<usize>,
) -> String {
    let join = |values: Vec<String>| values.join(", ");
    let mut fields = vec![Field::new("Project", &preview.project_id)];
    for (label, value) in [
        ("Priority", preview.priority.map(|tier| tier.to_string())),
        ("Effort", preview.effort.map(|tier| tier.to_string())),
        (
            "Tags",
            preview
                .tags
                .as_ref()
                .map(|tags| join(tags.iter().map(ToString::to_string).collect())),
        ),
        (
            "Blocked by",
            preview
                .blocked_by
                .as_ref()
                .map(|ids| join(ids.iter().map(ToString::to_string).collect())),
        ),
        ("Group", preview.grouping.group.clone()),
        (
            "Fold",
            preview
                .grouping
                .fold_choice
                .and_then(fold_choice_name)
                .map(str::to_string),
        ),
    ] {
        if let Some(value) = value {
            fields.push(Field::new(label, value));
        }
    }
    let mut output = format!(
        "Would add task: {}\n{}",
        preview.title,
        render_fields(&fields, color, columns)
    );
    let body = preview.body.as_ref().trim();
    if !body.is_empty() {
        output.push_str("\n\n");
        output.push_str(body);
    }
    output
}

pub(in crate::task) struct TaskContent<'a> {
    id: &'a str,
    title: &'a str,
    status: pb::TaskStatus,
    path: &'a str,
    body: &'a str,
    body_lines_omitted: usize,
    priority: Option<&'a str>,
    effort: Option<&'a str>,
    tags: Option<&'a str>,
    blocked_by: String,
    commits: Option<&'a str>,
    created_at: Option<&'a str>,
    completed_at: Option<&'a str>,
    claim: Option<&'a pb::TaskClaim>,
    attachments: Option<&'a pb::TaskAttachments>,
    group: Option<&'a str>,
    fold_choice: Option<&'static str>,
}

impl<'a> TaskContent<'a> {
    pub(in crate::task) fn with_body_lines_max(mut self, lines: TaskBodyLinesMax) -> Self {
        let lines_max = lines.into_inner();
        if lines_max == 0 {
            return self;
        }
        let body = self.body.trim_start_matches(['\r', '\n']);
        let end = body
            .split_inclusive('\n')
            .take(lines_max)
            .map(str::len)
            .sum();
        self.body = &body[..end];
        self.body_lines_omitted = body[end..].lines().count();
        self
    }

    /// Shows who is executing the task, from a response that carries the live claim.
    pub(in crate::task) fn with_claim(mut self, claim: Option<&'a pb::TaskClaim>) -> Self {
        self.claim = claim;
        self
    }

    /// Shows the task's group and fold choice, from a response that carries them.
    pub(in crate::task) fn with_grouping(
        mut self,
        group: Option<&'a str>,
        fold_choice: Option<i32>,
    ) -> Self {
        self.group = group;
        self.fold_choice = fold_choice.and_then(fold_choice_name);
        self
    }

    fn grouping_fields(&self) -> Vec<Field> {
        [("Group", self.group), ("Fold", self.fold_choice)]
            .into_iter()
            .filter_map(|(label, value)| value.map(|value| Field::new(label, value)))
            .collect()
    }

    fn running(&self, settings: &UserSettings) -> anyhow::Result<Option<String>> {
        let Some(claim) = self.claim else {
            return Ok(None);
        };
        let since = settings
            .datetime_format()
            .format(claim.claimed_at.parse()?)?;
        Ok(Some(format!("{} since {since}", super::claim_label(claim))))
    }

    /// Fields for the plan and documents that exist beside the task file.
    fn attachment_fields(&self) -> Vec<Field> {
        let Some(attachments) = self.attachments else {
            return Vec::new();
        };
        [
            ("Plan", attachments.plan_exists, &attachments.plan_path),
            ("Docs", attachments.docs_exists, &attachments.docs_path),
        ]
        .into_iter()
        .filter(|(_, exists, _)| *exists)
        .map(|(label, _, path)| Field::new(label, path))
        .collect()
    }
}

impl<'a> From<&'a pb::TaskRecord> for TaskContent<'a> {
    fn from(task: &'a pb::TaskRecord) -> Self {
        let blocked_by = task
            .blocked_by
            .as_ref()
            .and_then(|value| value.value.as_ref())
            .map_or_else(String::new, |value| match value {
                pb::stored_task_blocked_by::Value::Valid(ids) => ids.values.join(", "),
                pb::stored_task_blocked_by::Value::Malformed(value) => value.raw.clone(),
            });
        Self {
            id: &task.id,
            title: &task.title,
            status: pb::TaskStatus::try_from(task.status).unwrap_or(pb::TaskStatus::Unspecified),
            path: &task.locator,
            body: &task.body,
            body_lines_omitted: 0,
            priority: task.priority.as_deref(),
            effort: task.effort.as_deref(),
            tags: task.tags.as_deref(),
            blocked_by,
            commits: task.commits.as_deref(),
            created_at: task.created_at.as_deref(),
            completed_at: task.completed_at.as_deref(),
            claim: None,
            attachments: task.attachments.as_ref(),
            group: None,
            fold_choice: None,
        }
    }
}

impl<'a> From<&'a pb::ListedTask> for TaskContent<'a> {
    fn from(task: &'a pb::ListedTask) -> Self {
        Self {
            id: &task.id,
            title: &task.heading,
            status: pb::TaskStatus::try_from(task.status).unwrap_or(pb::TaskStatus::Unspecified),
            path: &task.file_path,
            body: &task.body,
            body_lines_omitted: 0,
            priority: task.priority.map(priority_name),
            effort: task.effort.map(effort_name),
            tags: task.raw_tags.as_deref(),
            blocked_by: if task.blocked_by_statuses.is_empty() {
                task.blocked_by.join(", ")
            } else {
                super::list::blocked_by_status_summary(&task.blocked_by_statuses)
            },
            commits: task.commits.as_deref(),
            created_at: task.created_at.as_deref(),
            completed_at: task.completed_at.as_deref(),
            claim: task.claim.as_ref(),
            attachments: task.attachments.as_ref(),
            group: task.group.as_deref(),
            fold_choice: task.fold_choice.and_then(fold_choice_name),
        }
    }
}

pub(in crate::task) fn rich(
    task: &TaskContent<'_>,
    settings: &UserSettings,
    color: bool,
    columns: Option<usize>,
) -> anyhow::Result<String> {
    let summary = super::render_task_summary(
        task.id,
        task.title,
        task.status,
        task.claim.is_some(),
        false,
        settings,
        color,
    );
    let mut fields = vec![Field::new("Path", task.path)];
    for (label, value) in [
        (
            "Priority",
            Some(
                task.priority
                    .unwrap_or(settings.default_priority().as_ref()),
            ),
        ),
        ("Effort", task.effort),
        ("Tags", task.tags),
        ("Commits", task.commits),
    ] {
        if let Some(value) = value {
            fields.push(Field::new(label, value));
        }
    }
    if !task.blocked_by.is_empty() {
        fields.push(Field::new("Blocked by", &task.blocked_by));
    }
    fields.extend(task.grouping_fields());
    if let Some(running) = task.running(settings)? {
        fields.push(Field::new("Running", running));
    }
    fields.extend(task.attachment_fields());
    for (label, timestamp) in [
        ("Completed", task.completed_at),
        ("Created", task.created_at),
    ] {
        if let Some(timestamp) = timestamp {
            fields.push(Field::new(
                label,
                settings.datetime_format().format(timestamp.parse()?)?,
            ));
        }
    }
    let mut output = format!(
        "{summary}\n\n{}\n\n",
        render_fields(&fields, color, columns)
    );
    output.push_str(task.body.trim_start_matches(['\r', '\n']));
    Ok(output)
}

pub(in crate::task) fn rich_projected(
    task: &TaskContent<'_>,
    settings: &UserSettings,
    color: bool,
    columns: Option<usize>,
) -> anyhow::Result<String> {
    use pwf_models::settings::TaskHeaderField;
    let projection = settings.task_header_fields().as_slice();
    let default_priority = settings.default_priority();
    let mut output = if projection.contains(&TaskHeaderField::Title) {
        super::render_task_summary(
            task.id,
            task.title,
            task.status,
            task.claim.is_some(),
            false,
            settings,
            color,
        )
    } else {
        super::task_summary::render_task_identifier(
            task.id,
            task.status,
            task.claim.is_some(),
            settings.task_status_colors(),
            color,
        )
    };
    let mut fields = Vec::new();
    for field in projection {
        let (label, value) = match field {
            TaskHeaderField::Title => continue,
            TaskHeaderField::Path => ("Path", Some(task.path)),
            TaskHeaderField::Status => (
                "Status",
                Some(crate::render::task_status_name(task.status as i32)),
            ),
            TaskHeaderField::Priority => (
                "Priority",
                Some(task.priority.unwrap_or(default_priority.as_ref())),
            ),
            TaskHeaderField::Effort => ("Effort", task.effort),
            TaskHeaderField::Tags => ("Tags", task.tags),
            TaskHeaderField::Commits => ("Commits", task.commits),
            TaskHeaderField::BlockedBy => (
                "Blocked by",
                (!task.blocked_by.is_empty()).then_some(task.blocked_by.as_str()),
            ),
            TaskHeaderField::Created | TaskHeaderField::Completed => {
                let (label, timestamp) = if *field == TaskHeaderField::Created {
                    ("Created", task.created_at)
                } else {
                    ("Completed", task.completed_at)
                };
                if let Some(timestamp) = timestamp {
                    fields.push(Field::new(
                        label,
                        settings.datetime_format().format(timestamp.parse()?)?,
                    ));
                }
                continue;
            }
        };
        if let Some(value) = value {
            fields.push(Field::new(label, value));
        }
    }
    fields.extend(task.grouping_fields());
    if let Some(running) = task.running(settings)? {
        fields.push(Field::new("Running", running));
    }
    fields.extend(task.attachment_fields());
    if !fields.is_empty() {
        output.push('\n');
        output.push_str(&render_fields(&fields, color, columns));
    }
    let body = task.body.trim_start_matches(['\r', '\n']);
    if !body.is_empty() {
        output.push_str("\n\n");
        output.push_str(body);
    }
    if task.body_lines_omitted > 0 {
        if color {
            output.push_str("\x1b[22;27;90m");
        }
        let _ = write!(
            output,
            "\n… {} body lines omitted; use --body-lines 0 to show all",
            task.body_lines_omitted
        );
        if color {
            output.push_str("\x1b[39m");
        }
    }
    Ok(output)
}

pub(in crate::task) fn rich_list(
    result: &pb::ListTasksResponse,
    settings: &UserSettings,
    color: bool,
    columns: Option<usize>,
) -> anyhow::Result<String> {
    if result.tasks.is_empty() {
        return Ok(super::render_list(
            result,
            result
                .project_task_path
                .as_deref()
                .unwrap_or("managed project task paths"),
            settings,
            color,
        ));
    }
    let mut output = String::new();
    for task in &result.tasks {
        if !output.is_empty() {
            if !output.ends_with('\n') {
                output.push('\n');
            }
            output.push('\n');
        }
        output.push_str(&rich(&TaskContent::from(task), settings, color, columns)?);
        let diagnostics = super::list::diagnostics(task);
        if !diagnostics.is_empty() {
            if !output.ends_with('\n') {
                output.push('\n');
            }
            output.push_str(&diagnostics);
        }
    }
    if result.hidden > 0 {
        let _ = write!(
            output,
            "\n... and {} more; use '--all' to list everything",
            result.hidden
        );
    }
    Ok(output)
}

pub(in crate::task) fn json_list(tasks: &[pb::ListedTask]) -> anyhow::Result<String> {
    let output = tasks
        .iter()
        .map(|task| {
            if let Some(issue) = task.blocked_by_issues.first() {
                anyhow::bail!(
                    "Malformed blocked_by metadata {:?} in {}: {}",
                    issue.raw,
                    issue.path,
                    issue.reason
                );
            }
            let tags = task
                .raw_tags
                .as_deref()
                .map(TaskTags::parse_frontmatter)
                .transpose()?;
            Ok(TaskOutput {
                id: Some(&task.id),
                project: task.project.clone(),
                title: &task.heading,
                status: crate::render::task_status_name(task.status),
                created: task
                    .created_at
                    .as_deref()
                    .map(str::parse::<TaskTimestamp>)
                    .transpose()?
                    .map(|time| time.date().to_string()),
                completed: task
                    .completed_at
                    .as_deref()
                    .map(str::parse::<TaskTimestamp>)
                    .transpose()?
                    .map(|time| time.date().to_string()),
                commits: task
                    .commits
                    .as_deref()
                    .map(|value| {
                        pwf_models::task::CommitRanges::try_new(value.trim_matches(['\'', '"']))
                    })
                    .transpose()?
                    .map(|value| value.to_string()),
                tags: tags.map(|tags| tags.iter().map(ToString::to_string).collect()),
                effort: task.effort.map(effort_name),
                priority: task.priority.map(priority_name),
                blocked_by: if task.blocked_by.is_empty() {
                    None
                } else {
                    Some(task.blocked_by.clone())
                },
                grouping: GroupingOutput {
                    group: task.group.as_deref(),
                    followup: followup(task.fold_choice),
                },
                claim: task.claim.as_ref().map(ClaimOutput::from),
                body: task.body.trim(),
            })
        })
        .collect::<anyhow::Result<Vec<_>>>()?;
    serde_json::to_string_pretty(&output).map_err(Into::into)
}

fn fold_choice_name(value: i32) -> Option<&'static str> {
    match pb::TaskFoldChoice::try_from(value).ok()? {
        pb::TaskFoldChoice::Followup => Some("followup"),
        pb::TaskFoldChoice::Independent => Some("independent"),
        pb::TaskFoldChoice::Unspecified => None,
    }
}

fn followup(fold_choice: Option<i32>) -> Option<bool> {
    match pb::TaskFoldChoice::try_from(fold_choice?).ok()? {
        pb::TaskFoldChoice::Followup => Some(true),
        pb::TaskFoldChoice::Independent => Some(false),
        pb::TaskFoldChoice::Unspecified => None,
    }
}

fn priority_name(value: i32) -> &'static str {
    match pb::PriorityTier::try_from(value).ok() {
        Some(pb::PriorityTier::Low) => "low",
        Some(pb::PriorityTier::Medium) => "medium",
        Some(pb::PriorityTier::High) => "high",
        Some(pb::PriorityTier::Highest) => "highest",
        Some(pb::PriorityTier::Unspecified) | None => "unspecified",
    }
}

fn effort_name(value: i32) -> &'static str {
    match pb::EffortTier::try_from(value).ok() {
        Some(pb::EffortTier::Low) => "low",
        Some(pb::EffortTier::Medium) => "medium",
        Some(pb::EffortTier::High) => "high",
        Some(pb::EffortTier::Highest) => "highest",
        Some(pb::EffortTier::Unspecified) | None => "unspecified",
    }
}

#[cfg(test)]
mod tests {
    use pwf_models::{
        revision::ContentRevision,
        task::{BlockedBy, CommitRanges, TaskBody, TaskId, TaskStatus, TaskTags, TaskTitle},
    };

    use super::*;

    #[test]
    fn body_line_caps_preserve_source_lines_and_identify_omitted_content() {
        let settings = UserSettings::default().with_task_header_fields(
            pwf_models::settings::TaskHeaderFields::try_new(vec![
                pwf_models::settings::TaskHeaderField::Title,
            ])
            .unwrap(),
        );
        for (body, limit, expected, omitted) in [
            ("", 1, "", 0),
            ("α\n\nβ\r\nγ", 2, "α\n\n", 2),
            ("α\n\nβ\r\nγ", 0, "α\n\nβ\r\nγ", 0),
            ("α\nβ\n", 2, "α\nβ\n", 0),
            ("\n\nα\nβ", 1, "α\n", 1),
        ] {
            let record = pb::TaskRecord {
                id: "FOO-0001".into(),
                title: "Task".into(),
                body: body.into(),
                ..Default::default()
            };
            let content =
                TaskContent::from(&record).with_body_lines_max(TaskBodyLinesMax::new(limit));
            assert_eq!(content.body, expected);
            assert_eq!(content.body_lines_omitted, omitted);
            let output = rich_projected(&content, &settings, false, Some(24)).unwrap();
            assert_eq!(output.contains("body lines omitted"), omitted > 0);
            assert_eq!(record.body, body);
        }
    }

    #[test]
    fn json_preserves_the_public_projection() {
        let task = Task {
            id: TaskId::try_new("FOO-0001").unwrap(),
            title: TaskTitle::try_new("Typed task").unwrap(),
            status: TaskStatus::Done,
            body: TaskBody::new("\n  authored body  \n"),
            created_at: Some("2026-07-26T12:34:56Z".parse().unwrap()),
            completed_at: Some("2026-08-12T12:34:56Z".parse().unwrap()),
            commits: Some(CommitRanges::try_new("a..b, c..d").unwrap()),
            tags: Some(TaskTags::parse_frontmatter("[rust, sqlite]").unwrap()),
            effort: Some("high".parse().unwrap()),
            priority: Some("highest".parse().unwrap()),
            blocked_by: Some(BlockedBy::try_new(["AUX-0014".parse().unwrap()]).unwrap()),
            revision: ContentRevision::try_new("a".repeat(64)).unwrap(),
        };
        let grouping = TaskGrouping {
            group: Some("release_prep/docs".to_string()),
            fold_choice: Some(pb::TaskFoldChoice::Independent as i32),
        };
        let claim = pb::TaskClaim {
            task_id: "FOO-0001".to_string(),
            agent: "claude".to_string(),
            box_name: Some("tower".to_string()),
            session_id: None,
            claimed_at: "2026-08-12T09:34:56-03:00".to_string(),
            conversation_id: Some("conversation-1".to_string()),
        };
        let value: serde_json::Value =
            serde_json::from_str(&json(&task, "foo".to_string(), &grouping, Some(&claim)).unwrap())
                .unwrap();
        assert_eq!(
            value,
            serde_json::json!({
                "id": "FOO-0001", "project": "foo", "title": "Typed task", "status": "done",
                "created": "2026-07-26", "completed": "2026-08-12", "commits": "a..b, c..d",
                "tags": ["rust", "sqlite"], "effort": "high", "priority": "highest",
                "blocked_by": ["AUX-0014"], "group": "release_prep/docs", "followup": false,
                "claim": {
                    "agent": "claude", "box_name": "tower", "session_id": null,
                    "conversation_id": "conversation-1", "claimed_at": "2026-08-12T09:34:56-03:00"
                },
                "body": "authored body"
            })
        );
    }
}
