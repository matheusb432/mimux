//! A project's open tasks as pwf lists them: groups and the tasks blocked by another folded
//! beneath, flattened into indented lines.

use pwf_models::task::{EffortTier, PriorityTier, TaskId};
use pwf_wire::pb;

/// One listed task, as its line shows it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct TaskSummary {
    pub(crate) id: TaskId,
    pub(crate) title: String,
    pub(crate) priority: Option<PriorityTier>,
    pub(crate) effort: Option<EffortTier>,
    /// An agent holds a live claim on it.
    pub(crate) running: bool,
    /// A task it is blocked by is still open.
    pub(crate) waiting: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum TaskLine {
    /// A group, named by the last segment of its path, with how many listed tasks it holds.
    Group {
        name: String,
        members: u64,
        depth: usize,
    },
    Task {
        task: TaskSummary,
        depth: usize,
        /// Listed beneath the task that blocks it rather than in a group.
        dependent: bool,
    },
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) struct TaskList {
    pub(crate) lines: Vec<TaskLine>,
    /// Rows beyond pwf's list cap.
    pub(crate) hidden: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, thiserror::Error)]
#[error("the tasks module listed a task this page cannot read")]
pub(crate) struct TaskListError;

/// The project's active tasks, as a tree of groups and blockers with their dependents.
pub(crate) fn list_request(project: &str) -> pb::ListTasksRequest {
    pb::ListTasksRequest {
        project_id: Some(project.to_owned()),
        status: Some(pb::TaskStatusFilter::Active.into()),
        detail: pb::ListDetail::Summary.into(),
        folding: pb::TaskListFolding::Tree.into(),
        ..pb::ListTasksRequest::default()
    }
}

impl TaskList {
    /// How many tasks pwf counts as open, shown or not.
    pub(crate) fn open_count(&self) -> u64 {
        let shown = self
            .lines
            .iter()
            .filter(|line| matches!(line, TaskLine::Task { .. }))
            .count();
        u64::try_from(shown)
            .unwrap_or(u64::MAX)
            .saturating_add(self.hidden)
    }

    pub(crate) fn from_response(response: pb::ListTasksResponse) -> Result<Self, TaskListError> {
        let mut lines = Vec::new();
        for row in response.rows {
            push_row(&mut lines, row, 0)?;
        }
        Ok(Self {
            lines,
            hidden: response.hidden,
        })
    }
}

fn push_row(
    lines: &mut Vec<TaskLine>,
    row: pb::TaskListRow,
    depth: usize,
) -> Result<(), TaskListError> {
    match row.row.ok_or(TaskListError)? {
        pb::task_list_row::Row::Task(task) => push_task(lines, task, depth, false),
        pb::task_list_row::Row::Group(group) => {
            let name = group
                .path
                .rsplit('/')
                .next()
                .unwrap_or(&group.path)
                .to_owned();
            lines.push(TaskLine::Group {
                name,
                members: group.member_count,
                depth,
            });
            for member in group.members {
                push_row(lines, member, depth + 1)?;
            }
            Ok(())
        }
    }
}

fn push_task(
    lines: &mut Vec<TaskLine>,
    row: pb::TaskListTaskRow,
    depth: usize,
    dependent: bool,
) -> Result<(), TaskListError> {
    let task = summary(row.task.ok_or(TaskListError)?)?;
    lines.push(TaskLine::Task {
        task,
        depth,
        dependent,
    });
    for dependent in row.dependents {
        push_task(lines, dependent, depth + 1, true)?;
    }
    Ok(())
}

fn summary(task: pb::ListedTask) -> Result<TaskSummary, TaskListError> {
    Ok(TaskSummary {
        id: TaskId::try_new(&task.id).map_err(|_| TaskListError)?,
        title: task.heading,
        priority: task.priority.and_then(priority),
        effort: task.effort.and_then(effort),
        running: task.claim.is_some(),
        waiting: task.blocked,
    })
}

pub(crate) fn priority(value: i32) -> Option<PriorityTier> {
    match pb::PriorityTier::try_from(value).ok()? {
        pb::PriorityTier::Low => Some(PriorityTier::Low),
        pb::PriorityTier::Medium => Some(PriorityTier::Medium),
        pb::PriorityTier::High => Some(PriorityTier::High),
        pb::PriorityTier::Highest => Some(PriorityTier::Highest),
        pb::PriorityTier::Unspecified => None,
    }
}

pub(crate) fn effort(value: i32) -> Option<EffortTier> {
    match pb::EffortTier::try_from(value).ok()? {
        pb::EffortTier::Low => Some(EffortTier::Low),
        pb::EffortTier::Medium => Some(EffortTier::Medium),
        pb::EffortTier::High => Some(EffortTier::High),
        pb::EffortTier::Highest => Some(EffortTier::Highest),
        pb::EffortTier::Unspecified => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn listed(id: &str, title: &str) -> pb::ListedTask {
        pb::ListedTask {
            id: id.to_owned(),
            heading: title.to_owned(),
            ..pb::ListedTask::default()
        }
    }

    fn task_row(task: pb::ListedTask, dependents: Vec<pb::TaskListTaskRow>) -> pb::TaskListTaskRow {
        pb::TaskListTaskRow {
            task: Some(task),
            dependent_count: dependents.len() as u64,
            dependents,
        }
    }

    #[test]
    fn groups_and_blockers_fold_their_tasks_one_level_deeper() {
        let mut claimed = listed("AB-0002", "draw the chart");
        claimed.claim = Some(pb::TaskClaim::default());
        claimed.priority = Some(pb::PriorityTier::High.into());
        let mut waiting = listed("AB-0003", "label the axes");
        waiting.blocked = true;
        let response = pb::ListTasksResponse {
            rows: vec![
                pb::TaskListRow {
                    row: Some(pb::task_list_row::Row::Group(pb::TaskListGroupRow {
                        path: "charts/axes".to_owned(),
                        member_count: 2,
                        representative: None,
                        members: vec![pb::TaskListRow {
                            row: Some(pb::task_list_row::Row::Task(task_row(
                                claimed,
                                vec![task_row(waiting, Vec::new())],
                            ))),
                        }],
                    })),
                },
                pb::TaskListRow {
                    row: Some(pb::task_list_row::Row::Task(task_row(
                        listed("AB-0001", "pick colors"),
                        Vec::new(),
                    ))),
                },
            ],
            hidden: 4,
            ..pb::ListTasksResponse::default()
        };

        let list = TaskList::from_response(response).unwrap();

        let shape: Vec<_> = list
            .lines
            .iter()
            .map(|line| match line {
                TaskLine::Group { name, depth, .. } => (name.clone(), *depth, false),
                TaskLine::Task {
                    task,
                    depth,
                    dependent,
                } => (task.id.to_string(), *depth, *dependent),
            })
            .collect();
        assert_eq!(
            shape,
            [
                ("axes".to_owned(), 0, false),
                ("AB-0002".to_owned(), 1, false),
                ("AB-0003".to_owned(), 2, true),
                ("AB-0001".to_owned(), 0, false),
            ]
        );
        let tasks: Vec<_> = list
            .lines
            .iter()
            .filter_map(|line| match line {
                TaskLine::Task { task, .. } => Some(task),
                TaskLine::Group { .. } => None,
            })
            .collect();
        assert!(tasks[0].running);
        assert_eq!(tasks[0].priority, Some(PriorityTier::High));
        assert!(tasks[1].waiting);
        assert_eq!(list.hidden, 4);
        assert_eq!(list.open_count(), 7, "three listed and four hidden");
    }

    #[test]
    fn a_task_id_pwf_could_not_have_written_fails_the_list() {
        let response = pb::ListTasksResponse {
            rows: vec![pb::TaskListRow {
                row: Some(pb::task_list_row::Row::Task(task_row(
                    listed("not an id", ""),
                    Vec::new(),
                ))),
            }],
            ..pb::ListTasksResponse::default()
        };

        assert_eq!(TaskList::from_response(response), Err(TaskListError));
    }
}
