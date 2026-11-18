//! Protobuf response mappings for task operations.

use pwf_models::task::{EffortTier, PriorityTier, TaskGroupPath, TaskId, TaskIdError, TaskStatus};

use super::super::fold_choice_value;
use crate::{confirmation, pb, task};

impl From<task::SearchResults> for pb::SearchTasksResponse {
    fn from(results: task::SearchResults) -> Self {
        Self {
            found: results
                .found
                .into_iter()
                .map(|found| pb::FoundTask {
                    task: Some(listed_task(found.task)),
                    indices: found.indices,
                })
                .collect(),
            hidden: results.hidden as u64,
            complete: true,
        }
    }
}

impl From<task::TaskMutationResult<task::BacklogTaskOutcome>> for pb::BacklogTaskResponse {
    fn from(result: task::TaskMutationResult<task::BacklogTaskOutcome>) -> Self {
        let task = result.task.map(task_mutation_summary);
        let outcome = match result.outcome {
            task::BacklogTaskOutcome::Backlogged => {
                pb::backlog_task_response::Outcome::Backlogged(pb::BackloggedTask { task })
            }
            task::BacklogTaskOutcome::AlreadyBacklogged => {
                pb::backlog_task_response::Outcome::AlreadyBacklogged(pb::AlreadyBackloggedTask {
                    task,
                })
            }
        };
        Self {
            outcome: Some(outcome),
        }
    }
}

impl From<task::TaskMutationResult<task::CreatedTask>> for pb::CloneTaskResponse {
    fn from(result: task::TaskMutationResult<task::CreatedTask>) -> Self {
        Self {
            id: result.outcome.id.into_string(),
            task: result.task.map(task_mutation_summary),
            created_groups: group_paths(&result.outcome.created_groups),
        }
    }
}

impl From<task::TaskMutationResult<task::CreatedTask>> for pb::CreateTaskFromFileResponse {
    fn from(result: task::TaskMutationResult<task::CreatedTask>) -> Self {
        Self {
            id: result.outcome.id.into_string(),
            task: result.task.map(task_mutation_summary),
        }
    }
}

#[must_use]
pub fn create_task_response(
    result: task::TaskMutationResult<task::CreatedTask>,
) -> pb::CreateTaskResponse {
    pb::CreateTaskResponse {
        id: result.outcome.id.into_string(),
        task: result.task.map(task_mutation_summary),
        created_groups: group_paths(&result.outcome.created_groups),
    }
}

#[must_use]
pub fn update_task_response(
    result: task::TaskMutationResult<task::EditedTask>,
) -> pb::UpdateTaskResponse {
    pb::UpdateTaskResponse {
        task: result.task.map(task_mutation_summary),
        created_groups: group_paths(&result.outcome.created_groups),
    }
}

fn group_paths(paths: &[TaskGroupPath]) -> Vec<String> {
    paths.iter().map(ToString::to_string).collect()
}

#[must_use]
pub fn cancel_task_response(result: task::TaskMutationResult<()>) -> pb::CancelTaskResponse {
    pb::CancelTaskResponse {
        task: result.task.map(task_mutation_summary),
    }
}

#[must_use]
pub fn complete_task_response(result: task::TaskMutationResult<()>) -> pb::CompleteTaskResponse {
    pb::CompleteTaskResponse {
        task: result.task.map(task_mutation_summary),
    }
}

fn task_mutation_summary(task: task::TaskMutationSummary) -> pb::TaskMutationSummary {
    pb::TaskMutationSummary {
        id: task.id.into_string(),
        title: task.title,
        status: match task.status {
            TaskStatus::Active => pb::TaskStatus::Active,
            TaskStatus::Done => pb::TaskStatus::Done,
            TaskStatus::Backlog => pb::TaskStatus::Backlog,
            TaskStatus::Cancelled => pb::TaskStatus::Cancelled,
        } as i32,
    }
}

#[must_use]
pub fn activate_task_result(
    result: task::TaskMutationResult<task::ActivateTaskOutcome>,
) -> pb::ActivateTaskResult {
    let task = result.task.map(task_mutation_summary);
    let outcome = match result.outcome {
        task::ActivateTaskOutcome::Activated => {
            pb::activate_task_result::Outcome::Activated(pb::ActivatedTask { task })
        }
        task::ActivateTaskOutcome::AlreadyActive => {
            pb::activate_task_result::Outcome::AlreadyActive(pb::AlreadyActiveTask { task })
        }
        task::ActivateTaskOutcome::Aborted => {
            pb::activate_task_result::Outcome::Aborted(pb::AbortedTaskOperation {})
        }
    };
    pb::ActivateTaskResult {
        outcome: Some(outcome),
    }
}

#[must_use]
pub fn delete_task_result(
    result: task::TaskMutationResult<task::DeleteTaskOutcome>,
) -> pb::DeleteTaskResult {
    let outcome = match result.outcome {
        task::DeleteTaskOutcome::Deleted => {
            pb::delete_task_result::Outcome::Deleted(pb::DeletedTask {
                task: result.task.map(task_mutation_summary),
            })
        }
        task::DeleteTaskOutcome::Aborted => {
            pb::delete_task_result::Outcome::Aborted(pb::AbortedTaskOperation {})
        }
    };
    pb::DeleteTaskResult {
        outcome: Some(outcome),
    }
}

impl From<task::GroupedTaskRecord> for pb::GetTaskRecordResponse {
    fn from(grouped: task::GroupedTaskRecord) -> Self {
        let task::GroupedTaskRecord {
            record,
            group,
            fold_choice,
        } = grouped;
        let blocked_by = match record.blocked_by {
            task::StoredBlockedBy::Absent => None,
            task::StoredBlockedBy::Valid(ids) => {
                Some(pb::stored_task_blocked_by::Value::Valid(pb::StringValues {
                    values: ids.into_iter().map(TaskId::into_string).collect(),
                }))
            }
            task::StoredBlockedBy::Malformed { raw, reason } => {
                Some(pb::stored_task_blocked_by::Value::Malformed(
                    pb::MalformedTaskBlockedBy { raw, reason },
                ))
            }
        }
        .map(|value| pb::StoredTaskBlockedBy { value: Some(value) });
        pb::GetTaskRecordResponse {
            record: Some(pb::TaskRecord {
                id: record.id.into_string(),
                title: record.title,
                status: task_status_value(record.status),
                created_at: record.created_at.map(|value| value.to_string()),
                completed_at: record.completed_at.map(|value| value.to_string()),
                commits: record.commits,
                tags: record.tags.map(task::RawTaskTags::into_string),
                effort: record.effort,
                priority: record.priority,
                blocked_by,
                body: record.body,
                source: record.source,
                locator: record.locator.into_display_string(),
                revision: record.revision.into_inner(),
                attachments: record.attachments.map(Into::into),
            }),
            claim: None,
            group: group.map(|group| group.to_string()),
            fold_choice: fold_choice.map(fold_choice_value),
        }
    }
}

impl From<task::RenderedTaskShorthand> for pb::RenderTaskShorthandResponse {
    fn from(rendered: task::RenderedTaskShorthand) -> Self {
        Self {
            title: rendered.title.into_inner(),
            body: rendered.body.into_string(),
        }
    }
}

impl From<task::TaskBodySections> for pb::GetTaskBodySectionsResponse {
    fn from(sections: task::TaskBodySections) -> Self {
        Self {
            preset: sections.preset,
            sections: sections
                .sections
                .into_iter()
                .map(|section| pb::TaskBodySection {
                    marker: section.marker,
                    header: section.header,
                    heading_level: u32::from(section.heading_level),
                    item_style: match section.item_style {
                        task::TaskBodyItemStyle::Bullet => pb::TaskBodyItemStyle::Bullet,
                        task::TaskBodyItemStyle::Numbered => pb::TaskBodyItemStyle::Numbered,
                        task::TaskBodyItemStyle::Paragraph => pb::TaskBodyItemStyle::Paragraph,
                    }
                    .into(),
                })
                .collect(),
        }
    }
}

/// Encodes a bounded native task DAG into its Protobuf response.
#[must_use]
pub fn get_task_dag_response(graph: task::TaskDag) -> pb::GetTaskDagResponse {
    let (root_id, nodes, edges) = graph.into_parts();
    pb::GetTaskDagResponse {
        root_id: root_id.into_string(),
        nodes: nodes.into_iter().map(task_dag_node).collect(),
        edges: edges
            .into_iter()
            .map(|edge| pb::TaskDagEdge {
                blocker_node_index: task_dag_node_index(edge.blocker_node_index),
                dependent_node_index: task_dag_node_index(edge.dependent_node_index),
            })
            .collect(),
    }
}

#[allow(clippy::cast_possible_truncation)]
fn task_dag_node_index(node_index: usize) -> u32 {
    // TaskDag construction bounds every edge index below its 512-node cap.
    node_index as u32
}

/// Decodes a Protobuf task-DAG response into its native representation.
///
/// # Errors
///
/// Returns [`DecodeGetTaskDagResponseError`] when a wire value cannot represent
/// a native task ID, lifecycle status, node, or node index.
pub fn decode_get_task_dag_response(
    response: pb::GetTaskDagResponse,
) -> Result<task::TaskDag, DecodeGetTaskDagResponseError> {
    let root_id =
        TaskId::try_new(response.root_id).map_err(DecodeGetTaskDagResponseError::RootTaskId)?;
    let nodes = response
        .nodes
        .into_iter()
        .enumerate()
        .map(|(node_index, node)| decode_task_dag_node(node_index, node))
        .collect::<Result<Vec<_>, DecodeGetTaskDagResponseError>>()?;
    let edges = response
        .edges
        .into_iter()
        .enumerate()
        .map(|(edge_index, edge)| {
            Ok(task::TaskDagEdge {
                blocker_node_index: usize::try_from(edge.blocker_node_index).map_err(|source| {
                    DecodeGetTaskDagResponseError::BlockerNodeIndex { edge_index, source }
                })?,
                dependent_node_index: usize::try_from(edge.dependent_node_index).map_err(
                    |source| DecodeGetTaskDagResponseError::DependentNodeIndex {
                        edge_index,
                        source,
                    },
                )?,
            })
        })
        .collect::<Result<Vec<_>, DecodeGetTaskDagResponseError>>()?;
    task::TaskDag::try_new(root_id, nodes, edges).map_err(Into::into)
}

/// Reports a task-DAG wire value that cannot be represented natively.
#[derive(Debug, thiserror::Error)]
pub enum DecodeGetTaskDagResponseError {
    #[error("task dependency graph has an invalid root task ID")]
    RootTaskId(#[source] TaskIdError),
    #[error("task dependency graph node {node_index} is empty")]
    EmptyNode { node_index: usize },
    #[error("task dependency graph node {node_index} has an invalid task ID")]
    NodeTaskId {
        node_index: usize,
        #[source]
        source: TaskIdError,
    },
    #[error("task dependency graph node {node_index} has invalid lifecycle status {value}")]
    NodeTaskStatus { node_index: usize, value: i32 },
    #[error("task dependency graph edge {edge_index} has an out-of-range blocker node index")]
    BlockerNodeIndex {
        edge_index: usize,
        #[source]
        source: std::num::TryFromIntError,
    },
    #[error("task dependency graph edge {edge_index} has an out-of-range dependent node index")]
    DependentNodeIndex {
        edge_index: usize,
        #[source]
        source: std::num::TryFromIntError,
    },
    #[error(transparent)]
    TaskDag(#[from] task::TaskDagError),
}

fn task_dag_node(node: task::TaskDagNode) -> pb::TaskDagNode {
    let value = match node {
        task::TaskDagNode::Task { id, title, status } => {
            pb::task_dag_node::Value::Task(pb::TaskDagTaskNode {
                id: id.into_string(),
                title,
                status: task_status_value(status),
            })
        }
        task::TaskDagNode::Missing { id } => {
            pb::task_dag_node::Value::Missing(pb::TaskDagMissingNode {
                id: id.into_string(),
            })
        }
        task::TaskDagNode::Unavailable { id } => {
            pb::task_dag_node::Value::Unavailable(pb::TaskDagUnavailableNode {
                id: id.into_string(),
            })
        }
        task::TaskDagNode::DepthLimit => {
            pb::task_dag_node::Value::DepthLimit(pb::TaskDagDepthLimitNode {})
        }
    };
    pb::TaskDagNode { value: Some(value) }
}

fn decode_task_dag_node(
    node_index: usize,
    node: pb::TaskDagNode,
) -> Result<task::TaskDagNode, DecodeGetTaskDagResponseError> {
    let value = node
        .value
        .ok_or(DecodeGetTaskDagResponseError::EmptyNode { node_index })?;
    match value {
        pb::task_dag_node::Value::Task(node) => Ok(task::TaskDagNode::Task {
            id: decode_task_dag_node_id(node_index, node.id)?,
            title: node.title,
            status: decode_task_dag_status(node_index, node.status)?,
        }),
        pb::task_dag_node::Value::Missing(node) => Ok(task::TaskDagNode::Missing {
            id: decode_task_dag_node_id(node_index, node.id)?,
        }),
        pb::task_dag_node::Value::Unavailable(node) => Ok(task::TaskDagNode::Unavailable {
            id: decode_task_dag_node_id(node_index, node.id)?,
        }),
        pb::task_dag_node::Value::DepthLimit(_) => Ok(task::TaskDagNode::DepthLimit),
    }
}

fn decode_task_dag_node_id(
    node_index: usize,
    id: String,
) -> Result<TaskId, DecodeGetTaskDagResponseError> {
    TaskId::try_new(id)
        .map_err(|source| DecodeGetTaskDagResponseError::NodeTaskId { node_index, source })
}

fn decode_task_dag_status(
    node_index: usize,
    value: i32,
) -> Result<TaskStatus, DecodeGetTaskDagResponseError> {
    match pb::TaskStatus::try_from(value) {
        Ok(pb::TaskStatus::Active) => Ok(TaskStatus::Active),
        Ok(pb::TaskStatus::Done) => Ok(TaskStatus::Done),
        Ok(pb::TaskStatus::Backlog) => Ok(TaskStatus::Backlog),
        Ok(pb::TaskStatus::Cancelled) => Ok(TaskStatus::Cancelled),
        Ok(pb::TaskStatus::Unspecified) | Err(_) => {
            Err(DecodeGetTaskDagResponseError::NodeTaskStatus { node_index, value })
        }
    }
}

pub fn list_tasks_response(tasks: task::ListedTasks) -> pb::ListTasksResponse {
    let next_page_token = tasks.next_page_token.as_ref().map(ToString::to_string);
    let status_filter = match tasks.status_filter {
        task::StatusFilter::Exact(TaskStatus::Active) => pb::TaskStatusFilter::Active,
        task::StatusFilter::Exact(TaskStatus::Done) => pb::TaskStatusFilter::Done,
        task::StatusFilter::Exact(TaskStatus::Backlog) => pb::TaskStatusFilter::Backlog,
        task::StatusFilter::Exact(TaskStatus::Cancelled) => pb::TaskStatusFilter::Cancelled,
        task::StatusFilter::All => pb::TaskStatusFilter::All,
    };
    let detail = match tasks.detail {
        task::ListDetail::Summary => pb::ListDetail::Summary,
        task::ListDetail::Detailed => pb::ListDetail::Detailed,
        task::ListDetail::Preview => pb::ListDetail::Preview,
    };
    let (listed, rows) = match tasks.folding {
        task::TaskListFolding::Flat => (
            tasks
                .rows
                .into_iter()
                .flat_map(task::TaskListRow::into_tasks)
                .map(listed_task)
                .collect(),
            Vec::new(),
        ),
        task::TaskListFolding::Folded | task::TaskListFolding::Tree => (
            Vec::new(),
            tasks.rows.into_iter().map(task_list_row).collect(),
        ),
    };
    pb::ListTasksResponse {
        tasks: listed,
        rows,
        hidden: tasks.hidden as u64,
        project: tasks
            .project
            .map(pwf_models::project::ProjectName::into_inner),
        project_task_path: tasks.project_task_path.map(|path| path.to_string()),
        status_filter: status_filter as i32,
        detail: detail as i32,
        next_page_token,
    }
}

#[must_use]
pub fn delete_task_preflight(
    confirmation: &confirmation::RemoveTaskConfirmation,
) -> pb::DeleteTaskPreflight {
    pb::DeleteTaskPreflight {
        confirmation: Some(delete_task_confirmation(confirmation)),
    }
}

#[must_use]
pub fn activate_task_preflight(
    confirmation: &confirmation::ActivateTaskConfirmation,
) -> pb::ActivateTaskPreflight {
    pb::ActivateTaskPreflight {
        confirmation: Some(activate_task_confirmation(confirmation)),
    }
}

#[must_use]
pub fn delete_task_confirmation(
    confirmation: &confirmation::RemoveTaskConfirmation,
) -> pb::DeleteTaskConfirmation {
    pb::DeleteTaskConfirmation {
        task_id: confirmation.task_identifier.to_string(),
        project: confirmation.project.to_string(),
        title: confirmation.title.to_string(),
        status: task_status_value(confirmation.status),
        file_path: confirmation.file_path.to_string(),
        obsidian_vault: match &confirmation.deletion {
            crate::confirmation::TaskDeletion::HardDelete => None,
            crate::confirmation::TaskDeletion::MoveToTrash { obsidian_vault } => {
                Some(obsidian_vault.to_string_lossy().into_owned())
            }
        },
        trash_folder: confirmation
            .deletion
            .trash_folder()
            .map(|path| path.to_string_lossy().into_owned()),
        attachments: confirmation
            .attachments
            .iter()
            .map(|path| path.to_string_lossy().into_owned())
            .collect(),
    }
}

impl From<task::TaskAttachments> for pb::TaskAttachments {
    fn from(attachments: task::TaskAttachments) -> Self {
        Self {
            plan_path: attachments.plan.path.to_string_lossy().into_owned(),
            plan_exists: attachments.plan.exists,
            docs_path: attachments.docs.path.to_string_lossy().into_owned(),
            docs_exists: attachments.docs.exists,
        }
    }
}

#[must_use]
pub fn activate_task_confirmation(
    confirmation: &confirmation::ActivateTaskConfirmation,
) -> pb::ActivateTaskConfirmation {
    pb::ActivateTaskConfirmation {
        task_id: confirmation.task_identifier.to_string(),
        project: confirmation.project.to_string(),
        completion_date: confirmation.completion_date.map(|date| date.to_string()),
        commits: confirmation.commit_provenance.clone(),
        report: confirmation.report.clone(),
    }
}

pub(crate) fn blocked_by_status(status: task::BlockedByStatus) -> pb::BlockedByStatus {
    let (resolution, task_status, reason) = match status.resolution {
        task::BlockedByResolution::Found(status) => (
            pb::BlockedByResolutionKind::Found,
            Some(task_status_value(status)),
            None,
        ),
        task::BlockedByResolution::Missing => (pb::BlockedByResolutionKind::Missing, None, None),
        task::BlockedByResolution::Unavailable { reason } => {
            (pb::BlockedByResolutionKind::Unavailable, None, Some(reason))
        }
    };
    pb::BlockedByStatus {
        id: status.id.into_string(),
        title: status.title,
        resolution: resolution as i32,
        status: task_status,
        reason,
    }
}

pub(crate) fn blocked_by_issue(issue: task::BlockedByIssue) -> pb::BlockedByIssue {
    match issue {
        task::BlockedByIssue::Malformed { path, raw, reason } => pb::BlockedByIssue {
            path: path.to_string(),
            raw,
            reason,
        },
    }
}

fn task_list_row(row: task::TaskListRow) -> pb::TaskListRow {
    let row = match row {
        task::TaskListRow::Task(row) => pb::task_list_row::Row::Task(task_list_task_row(row)),
        task::TaskListRow::Group(row) => pb::task_list_row::Row::Group(pb::TaskListGroupRow {
            path: row.path.to_string(),
            member_count: row.member_count as u64,
            representative: Some(listed_task(row.representative)),
            members: row.members.into_iter().map(task_list_row).collect(),
        }),
    };
    pb::TaskListRow { row: Some(row) }
}

fn task_list_task_row(row: task::TaskListTaskRow) -> pb::TaskListTaskRow {
    pb::TaskListTaskRow {
        task: Some(listed_task(row.task)),
        dependent_count: row.dependent_count as u64,
        dependents: row.dependents.into_iter().map(task_list_task_row).collect(),
    }
}

pub(crate) fn listed_task(task: task::ListedTask) -> pb::ListedTask {
    let mut view = pb::ListedTask {
        id: task.id.into_string(),
        file_path: task.file_path.into_display_string(),
        project: task.project.into_inner(),
        status: task_status_value(task.status),
        heading: task.heading.to_string(),
        effort: task.effort.map(effort_tier_value),
        raw_tags: task.tags.map(task::RawTaskTags::into_string),
        created: task.created.map(|date| date.to_string()),
        priority: task.priority.map(priority_tier_value),
        blocked: task.blocked,
        group: task.group.map(|group| group.to_string()),
        fold_choice: task.fold_choice.map(fold_choice_value),
        ..Default::default()
    };
    if let Some(details) = task.details {
        view.source = details.source;
        view.created_at = details.created_at.map(|value| value.to_string());
        view.completed_at = details.completed_at.map(|value| value.to_string());
        view.commits = details.commits;
        view.body = details.body.into_string();
        view.project_path = details
            .project_path
            .map(pwf_models::project::ProjectSourceValue::into_inner);
        view.launch_issues = details.launch.issues().iter().map(task_issue).collect();
        view.blocked_by = details
            .blocked_by
            .map_or_default(|blockers| blockers.iter().map(ToString::to_string).collect());
        view.blocked_by_statuses = details
            .blocked_by_statuses
            .into_iter()
            .map(blocked_by_status)
            .collect();
        view.blocked_by_issues = details
            .blocked_by_issues
            .into_iter()
            .map(blocked_by_issue)
            .collect();
        view.attachments = details.attachments.map(Into::into);
    }
    view
}

fn task_issue(issue: &task::TaskIssue) -> pb::TaskIssue {
    match issue {
        task::TaskIssue::PlaceholderBody => pb::TaskIssue {
            kind: pb::TaskIssueKind::PlaceholderBody as i32,
        },
    }
}

pub(super) fn task_status_value(status: TaskStatus) -> i32 {
    match status {
        TaskStatus::Active => pb::TaskStatus::Active as i32,
        TaskStatus::Done => pb::TaskStatus::Done as i32,
        TaskStatus::Backlog => pb::TaskStatus::Backlog as i32,
        TaskStatus::Cancelled => pb::TaskStatus::Cancelled as i32,
    }
}

pub(super) fn effort_tier_value(effort: EffortTier) -> i32 {
    match effort {
        EffortTier::Low => pb::EffortTier::Low as i32,
        EffortTier::Medium => pb::EffortTier::Medium as i32,
        EffortTier::High => pb::EffortTier::High as i32,
        EffortTier::Highest => pb::EffortTier::Highest as i32,
    }
}

pub(super) fn priority_tier_value(priority: PriorityTier) -> i32 {
    match priority {
        PriorityTier::Low => pb::PriorityTier::Low as i32,
        PriorityTier::Medium => pb::PriorityTier::Medium as i32,
        PriorityTier::High => pb::PriorityTier::High as i32,
        PriorityTier::Highest => pb::PriorityTier::Highest as i32,
    }
}

#[cfg(test)]
mod tests {
    use pwf_models::task::{TaskId, TaskStatus};

    use super::{DecodeGetTaskDagResponseError, decode_get_task_dag_response};
    use crate::{pb, task};

    #[test]
    fn task_dag_response_decodes_to_native_values() {
        let task_dag = decode_get_task_dag_response(pb::GetTaskDagResponse {
            root_id: "PWF-0001".to_string(),
            nodes: vec![
                task_node("PWF-0001", pb::TaskStatus::Active),
                node(pb::task_dag_node::Value::Missing(pb::TaskDagMissingNode {
                    id: "PWF-0002".to_string(),
                })),
                node(pb::task_dag_node::Value::Unavailable(
                    pb::TaskDagUnavailableNode {
                        id: "AUX-0001".to_string(),
                    },
                )),
                node(pb::task_dag_node::Value::DepthLimit(
                    pb::TaskDagDepthLimitNode {},
                )),
            ],
            edges: vec![
                pb::TaskDagEdge {
                    blocker_node_index: 1,
                    dependent_node_index: 0,
                },
                pb::TaskDagEdge {
                    blocker_node_index: 2,
                    dependent_node_index: 0,
                },
                pb::TaskDagEdge {
                    blocker_node_index: 3,
                    dependent_node_index: 0,
                },
            ],
        })
        .unwrap();

        assert_eq!(
            task_dag,
            task::TaskDag::try_new(
                task_id("PWF-0001"),
                vec![
                    task::TaskDagNode::Task {
                        id: task_id("PWF-0001"),
                        title: "task PWF-0001".to_string(),
                        status: TaskStatus::Active,
                    },
                    task::TaskDagNode::Missing {
                        id: task_id("PWF-0002"),
                    },
                    task::TaskDagNode::Unavailable {
                        id: task_id("AUX-0001"),
                    },
                    task::TaskDagNode::DepthLimit,
                ],
                vec![
                    task::TaskDagEdge {
                        blocker_node_index: 1,
                        dependent_node_index: 0,
                    },
                    task::TaskDagEdge {
                        blocker_node_index: 2,
                        dependent_node_index: 0,
                    },
                    task::TaskDagEdge {
                        blocker_node_index: 3,
                        dependent_node_index: 0,
                    },
                ],
            )
            .unwrap()
        );
    }

    #[test]
    fn task_dag_response_rejects_an_empty_node() {
        let error = decode_get_task_dag_response(pb::GetTaskDagResponse {
            root_id: "PWF-0001".to_string(),
            nodes: vec![pb::TaskDagNode { value: None }],
            edges: Vec::new(),
        })
        .unwrap_err();

        assert!(matches!(
            error,
            DecodeGetTaskDagResponseError::EmptyNode { node_index: 0 }
        ));
    }

    #[test]
    fn task_dag_response_rejects_an_invalid_task_id() {
        let error = decode_get_task_dag_response(pb::GetTaskDagResponse {
            root_id: "PWF-0001".to_string(),
            nodes: vec![task_node("invalid", pb::TaskStatus::Active)],
            edges: Vec::new(),
        })
        .unwrap_err();

        assert!(matches!(
            error,
            DecodeGetTaskDagResponseError::NodeTaskId { node_index: 0, .. }
        ));
    }

    #[test]
    fn task_dag_response_rejects_an_invalid_task_status() {
        let error = decode_get_task_dag_response(pb::GetTaskDagResponse {
            root_id: "PWF-0001".to_string(),
            nodes: vec![task_node("PWF-0001", pb::TaskStatus::Unspecified)],
            edges: Vec::new(),
        })
        .unwrap_err();

        assert!(matches!(
            error,
            DecodeGetTaskDagResponseError::NodeTaskStatus {
                node_index: 0,
                value: 0,
            }
        ));
    }

    fn node(value: pb::task_dag_node::Value) -> pb::TaskDagNode {
        pb::TaskDagNode { value: Some(value) }
    }

    fn task_node(id: &str, status: pb::TaskStatus) -> pb::TaskDagNode {
        node(pb::task_dag_node::Value::Task(pb::TaskDagTaskNode {
            id: id.to_string(),
            title: format!("task {id}"),
            status: status as i32,
        }))
    }

    fn task_id(value: &str) -> TaskId {
        TaskId::try_new(value).unwrap()
    }
}
