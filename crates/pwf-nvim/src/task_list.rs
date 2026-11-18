//! Lists tasks as folded picker rows, bounded by a caller-selected cap of top-level rows.

use std::{fmt::Write as _, path::PathBuf};

use pwf_client::{PwfClient, pb};
use pwf_models::task::{TaskId, TaskListLimit, TaskTags};
use serde::Deserialize;

use crate::OperationError;

/// Bounds nesting in the server's tree listing, which folds at most 32 blockers deep inside at
/// most eight levels of groups.
const DEPTH_MAX: usize = 64;
/// Starts and ends faint italic text for blocked tasks; fzf reads ANSI styles with `--ansi`.
const FAINT: &str = "\x1b[2;3m";
const NORMAL: &str = "\x1b[22;23m";

/// Decoded from a string: `rmpv` reads unit enum variants only from integers or maps.
#[derive(Debug, Deserialize)]
#[serde(try_from = "String")]
pub(crate) enum StatusScope {
    Active,
    Backlog,
    Done,
    Cancelled,
    All,
}

impl TryFrom<String> for StatusScope {
    type Error = String;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        match value.as_str() {
            "active" => Ok(Self::Active),
            "backlog" => Ok(Self::Backlog),
            "done" => Ok(Self::Done),
            "cancelled" => Ok(Self::Cancelled),
            "all" => Ok(Self::All),
            _ => Err(format!(
                "unknown status scope {value:?}; expected active, backlog, done, cancelled, or all"
            )),
        }
    }
}

#[derive(Debug)]
pub(crate) struct TaskListing {
    pub(crate) rows: Vec<TaskNode>,
    /// Top-level rows beyond the requested limit.
    pub(crate) hidden: u64,
}

/// One listed task's picker text: its identifier field and the text after it.
#[derive(Debug)]
pub(crate) struct TaskEntry {
    pub(crate) id: String,
    pub(crate) path: PathBuf,
    /// The identifier, faint when blocked.
    pub(crate) lead: String,
    /// Title, tags, and closed status, the title faint when blocked.
    pub(crate) text: String,
}

/// A listed task with the tasks folded under it, or a group with its members.
#[derive(Debug)]
pub(crate) enum TaskNode {
    Task {
        entry: TaskEntry,
        /// Folded dependents at any depth.
        dependent_count: u64,
        dependents: Vec<TaskNode>,
    },
    Group {
        project: String,
        path: String,
        member_count: u64,
        representative: String,
        members: Vec<TaskNode>,
    },
}

impl TaskNode {
    /// The task this row opens and previews: a group's representative.
    pub(crate) fn lead(&self) -> &str {
        match self {
            Self::Task { entry, .. } => &entry.id,
            Self::Group { representative, .. } => representative,
        }
    }

    /// Every task in this row, in list order.
    pub(crate) fn entries(&self) -> Vec<&TaskEntry> {
        let mut entries = Vec::new();
        self.collect_entries(&mut entries);
        entries
    }

    fn collect_entries<'a>(&'a self, entries: &mut Vec<&'a TaskEntry>) {
        match self {
            Self::Task {
                entry, dependents, ..
            } => {
                entries.push(entry);
                for dependent in dependents {
                    dependent.collect_entries(entries);
                }
            }
            Self::Group { members, .. } => {
                for member in members {
                    member.collect_entries(entries);
                }
            }
        }
    }
}

pub(crate) async fn execute(
    client: &PwfClient,
    project: Option<String>,
    status: StatusScope,
    limit: TaskListLimit,
) -> Result<TaskListing, OperationError> {
    let status = match status {
        StatusScope::Active => pb::TaskStatusFilter::Active,
        StatusScope::Backlog => pb::TaskStatusFilter::Backlog,
        StatusScope::Done => pb::TaskStatusFilter::Done,
        StatusScope::Cancelled => pb::TaskStatusFilter::Cancelled,
        StatusScope::All => pb::TaskStatusFilter::All,
    };
    let limit = limit.get();
    let request = pb::ListTasksRequest {
        project_id: project,
        number: Some(limit as u64),
        status: Some(status as i32),
        detail: pb::ListDetail::Summary as i32,
        page_size: u32::try_from(limit)
            .map_err(|error| OperationError::InvalidRequest(error.to_string()))?,
        folding: pb::TaskListFolding::Tree as i32,
        ..Default::default()
    };
    let page = client.task().list_tasks(request).await?;
    if page.rows.len() > limit || page.next_page_token.is_some() {
        return Err(OperationError::UnboundedTaskListing);
    }
    Ok(TaskListing {
        rows: page
            .rows
            .into_iter()
            .map(|row| task_node(row, 0))
            .collect::<Result<_, _>>()?,
        hidden: page.hidden,
    })
}

fn task_node(row: pb::TaskListRow, depth: usize) -> Result<TaskNode, OperationError> {
    match row.row {
        Some(pb::task_list_row::Row::Task(task)) => task_row_node(task, depth),
        Some(pb::task_list_row::Row::Group(group)) => {
            check_depth(depth)?;
            let representative = group
                .representative
                .ok_or_else(|| invalid("a group row without its representative"))?;
            let members = group
                .members
                .into_iter()
                .map(|member| task_node(member, depth + 1))
                .collect::<Result<Vec<_>, _>>()?;
            if !members
                .iter()
                .flat_map(TaskNode::entries)
                .any(|entry| entry.id == representative.id)
            {
                return Err(invalid(
                    "a group without its representative among its members",
                ));
            }
            let project = TaskId::try_new(&representative.id)
                .map_err(|error| OperationError::InvalidTask(error.to_string()))?
                .project_id()
                .to_string();
            Ok(TaskNode::Group {
                project,
                path: group.path,
                member_count: group.member_count,
                representative: representative.id,
                members,
            })
        }
        None => Err(invalid("an empty task row")),
    }
}

fn task_row_node(row: pb::TaskListTaskRow, depth: usize) -> Result<TaskNode, OperationError> {
    check_depth(depth)?;
    let task = row
        .task
        .ok_or_else(|| invalid("a task row without its task"))?;
    Ok(TaskNode::Task {
        entry: task_entry(task)?,
        dependent_count: row.dependent_count,
        dependents: row
            .dependents
            .into_iter()
            .map(|dependent| task_row_node(dependent, depth + 1))
            .collect::<Result<_, _>>()?,
    })
}

fn check_depth(depth: usize) -> Result<(), OperationError> {
    if depth >= DEPTH_MAX {
        return Err(invalid("task rows nested more than 64 levels deep"));
    }
    Ok(())
}

fn invalid(what: &str) -> OperationError {
    OperationError::InvalidTask(what.to_string())
}

pub(crate) fn task_entry(task: pb::ListedTask) -> Result<TaskEntry, OperationError> {
    let mut suffix = String::new();
    if let Some(raw) = task.raw_tags.as_deref() {
        let tags = TaskTags::parse_frontmatter(raw)
            .map_err(|error| OperationError::InvalidTask(format!("{}: {error}", task.id)))?;
        for tag in tags.iter() {
            let _ = write!(suffix, " #{}", clean_text(tag.as_ref()));
        }
    }
    let status = match pb::TaskStatus::try_from(task.status) {
        Ok(pb::TaskStatus::Active) => None,
        Ok(pb::TaskStatus::Done) => Some("done"),
        Ok(pb::TaskStatus::Cancelled) => Some("cancelled"),
        Ok(pb::TaskStatus::Backlog) => Some("backlog"),
        Ok(pb::TaskStatus::Unspecified) | Err(_) => {
            return Err(OperationError::InvalidTask(format!(
                "{}: unknown status {}",
                task.id, task.status
            )));
        }
    };
    if let Some(status) = status {
        let _ = write!(suffix, " [{status}]");
    }
    let id = clean_text(&task.id);
    let heading = clean_text(&task.heading);
    let (lead, text) = if task.blocked {
        (
            format!("{FAINT}{id}{NORMAL}"),
            format!("{FAINT}{heading}{NORMAL}{suffix}"),
        )
    } else {
        (id.clone(), heading + &suffix)
    };
    Ok(TaskEntry {
        id,
        path: PathBuf::from(task.file_path),
        lead,
        text,
    })
}

/// Replaces control characters so record text cannot inject picker rows, fields, or styles.
pub(crate) fn clean_text(text: &str) -> String {
    text.chars()
        .map(|character| {
            if character.is_control() {
                ' '
            } else {
                character
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn listed_task(status: pb::TaskStatus, raw_tags: Option<&str>) -> pb::ListedTask {
        pb::ListedTask {
            id: "PWF-0007".to_string(),
            heading: "ship the picker".to_string(),
            status: status as i32,
            raw_tags: raw_tags.map(str::to_string),
            ..Default::default()
        }
    }

    #[test]
    fn entry_lists_tags_marks_closed_statuses_and_fades_blocked_tasks() {
        let entry = task_entry(listed_task(pb::TaskStatus::Active, Some("[nvim, ux]"))).unwrap();
        assert_eq!(
            (entry.lead.as_str(), entry.text.as_str()),
            ("PWF-0007", "ship the picker #nvim #ux")
        );
        let entry = task_entry(listed_task(pb::TaskStatus::Done, None)).unwrap();
        assert_eq!(entry.text, "ship the picker [done]");
        let mut blocked = listed_task(pb::TaskStatus::Backlog, Some("[ux]"));
        blocked.blocked = true;
        blocked.heading = "ship\tthe picker".into();
        let entry = task_entry(blocked).unwrap();
        assert_eq!(entry.lead, "\x1b[2;3mPWF-0007\x1b[22;23m");
        assert_eq!(
            entry.text,
            "\x1b[2;3mship the picker\x1b[22;23m #ux [backlog]"
        );
    }

    #[test]
    fn tree_rows_keep_members_and_reject_groups_without_their_representative() {
        let task = |id: &str| pb::TaskListTaskRow {
            task: Some(pb::ListedTask {
                id: id.into(),
                status: pb::TaskStatus::Active as i32,
                ..Default::default()
            }),
            ..Default::default()
        };
        let group = |representative: &str| pb::TaskListRow {
            row: Some(pb::task_list_row::Row::Group(pb::TaskListGroupRow {
                path: "release_prep".into(),
                member_count: 2,
                representative: Some(pb::ListedTask {
                    id: representative.into(),
                    ..Default::default()
                }),
                members: vec![pb::TaskListRow {
                    row: Some(pb::task_list_row::Row::Task(pb::TaskListTaskRow {
                        dependent_count: 1,
                        dependents: vec![task("PWF-0002")],
                        ..task("PWF-0001")
                    })),
                }],
            })),
        };
        let node = task_node(group("PWF-0002"), 0).unwrap();
        assert_eq!(node.lead(), "PWF-0002");
        assert_eq!(
            node.entries()
                .iter()
                .map(|entry| entry.id.as_str())
                .collect::<Vec<_>>(),
            ["PWF-0001", "PWF-0002"]
        );
        assert!(task_node(group("PWF-0009"), 0).is_err());
    }
}
