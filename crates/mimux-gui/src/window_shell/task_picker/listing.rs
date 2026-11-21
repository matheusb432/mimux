//! The picker's tasks in display order, and what a row and the preview show of each.

use std::{cmp::Reverse, collections::HashSet};

use mimux_models::{
    ProjectId,
    agents::AgentTaskId,
    task_session::task_project_code,
    task_tracker::{
        TrackedTask, TrackedTaskClaim, TrackedTaskListing,
        search::{TrackedTaskMatch, rank},
    },
};

use super::{Highlight, TaskPickerTaskPreview, TaskPickerTaskRow};
use crate::window_shell::palette::Highlighted;

/// A task where the picker lists it, with what matched the search.
pub(super) struct ListedTask<'a> {
    pub task: &'a TrackedTask,
    pub matched: TrackedTaskMatch,
}

/// The picker's rows: the listed tasks, then the New task row when it shows.
pub(super) struct Entries<'a> {
    pub tasks: Vec<ListedTask<'a>>,
    pub new_task: bool,
}

impl Entries<'_> {
    pub fn len(&self) -> usize {
        self.tasks.len() + usize::from(self.new_task)
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The row at `index`.
    pub fn at(&self, index: usize) -> Option<Highlight> {
        match self.tasks.get(index) {
            Some(entry) => Some(Highlight::Task(entry.task.id.clone())),
            None => (self.new_task && index == self.tasks.len()).then_some(Highlight::NewTask),
        }
    }

    /// Where `highlight`'s row is, if it shows.
    pub fn position(&self, highlight: &Highlight) -> Option<usize> {
        match highlight {
            Highlight::Task(id) => self.tasks.iter().position(|entry| entry.task.id == *id),
            Highlight::NewTask => self.new_task.then_some(self.tasks.len()),
        }
    }
}

/// The tasks matching `query`: the shown tab's project's first, then the rest, each newest first
/// and then by ID from the highest; a query ranks closer matches first.
pub(super) fn listed<'a>(
    listing: &'a TrackedTaskListing,
    current_project: Option<&ProjectId>,
    query: &str,
) -> Vec<ListedTask<'a>> {
    let mut tasks: Vec<&TrackedTask> = listing.tasks.iter().collect();
    tasks.sort_by_cached_key(|task| {
        let in_current_project = current_project
            .is_some_and(|project| task_project_code(&task.id).as_ref() == Some(project));
        (
            Reverse(in_current_project),
            Reverse(task.created_on),
            Reverse(task.id.clone()),
        )
    });
    rank(&tasks, query)
        .into_iter()
        .filter_map(|matched| {
            Some(ListedTask {
                task: tasks.get(matched.task)?,
                matched,
            })
        })
        .collect()
}

/// The listing's task IDs, which the blockers a row shows are among.
pub(super) fn active_ids(listing: Option<&TrackedTaskListing>) -> HashSet<&AgentTaskId> {
    listing
        .into_iter()
        .flat_map(|listing| &listing.tasks)
        .map(|task| &task.id)
        .collect()
}

pub(super) fn row(
    listed: &ListedTask<'_>,
    active: &HashSet<&AgentTaskId>,
    marked: bool,
    highlighted: bool,
) -> TaskPickerTaskRow {
    let task = listed.task;
    TaskPickerTaskRow {
        task: task.id.clone(),
        id: Highlighted {
            text: task.id.to_string(),
            positions: listed.matched.id_positions.clone(),
        },
        title: Highlighted {
            text: task.title.to_string(),
            positions: listed.matched.title_positions.clone(),
        },
        effort: task.effort,
        priority: task.priority,
        running: task.claim.as_ref().map(running),
        waiting_on: waiting_on(task, active),
        marked,
        highlighted,
    }
}

pub(super) fn preview(task: &TrackedTask, active: &HashSet<&AgentTaskId>) -> TaskPickerTaskPreview {
    TaskPickerTaskPreview {
        task: task.id.clone(),
        title: task.title.to_string(),
        effort: task.effort,
        priority: task.priority,
        created_on: task.created_on.to_string(),
        group: task.group.as_ref().map(ToString::to_string),
        running: task.claim.as_ref().map(running),
        waiting_on: waiting_on(task, active),
        body: task.body.as_str().to_owned(),
        body_cut: task.body.is_cut(),
    }
}

/// Such as `claude on desk`.
fn running(claim: &TrackedTaskClaim) -> String {
    match &claim.box_name {
        Some(box_name) => format!("{} on {box_name}", claim.agent),
        None => claim.agent.to_string(),
    }
}

/// The task's blockers that are listed: pwf keeps done blockers in `blocked_by`, and those no
/// longer hold the task back.
fn waiting_on(task: &TrackedTask, active: &HashSet<&AgentTaskId>) -> Vec<AgentTaskId> {
    task.blocked_by
        .iter()
        .filter(|blocker| active.contains(blocker))
        .cloned()
        .collect()
}
