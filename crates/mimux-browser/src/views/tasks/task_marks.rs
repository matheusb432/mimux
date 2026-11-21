//! The tasks marked in the tasks sheet for one `pwf session`, at most as many as a session takes.

use pwf_models::task::TaskId;

use super::task_list::{TaskLine, TaskList, TaskSummary};

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct TaskMarks {
    marked: Vec<TaskId>,
    marks_max: usize,
}

/// What a tap on a task did to the marks.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum TaskMarkToggle {
    Marked,
    Unmarked,
    /// The task stays unmarked: the marks already hold as many tasks as a session takes.
    Full,
}

impl TaskMarks {
    /// No marks, taking at most `marks_max` tasks.
    pub(crate) const fn new(marks_max: usize) -> Self {
        Self {
            marked: Vec::new(),
            marks_max,
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.marked.is_empty()
    }

    pub(crate) fn len(&self) -> usize {
        self.marked.len()
    }

    pub(crate) fn is_full(&self) -> bool {
        self.marked.len() >= self.marks_max
    }

    pub(crate) const fn marks_max(&self) -> usize {
        self.marks_max
    }

    pub(crate) fn contains(&self, task: &TaskId) -> bool {
        self.marked.contains(task)
    }

    /// Marks `task` unless the marks are full; a marked task stays marked.
    pub(crate) fn mark(&mut self, task: &TaskId) {
        if !self.contains(task) && !self.is_full() {
            self.marked.push(task.clone());
        }
    }

    pub(crate) fn toggle(&mut self, task: &TaskId) -> TaskMarkToggle {
        if self.contains(task) {
            self.unmark(task);
            TaskMarkToggle::Unmarked
        } else if self.is_full() {
            TaskMarkToggle::Full
        } else {
            self.marked.push(task.clone());
            TaskMarkToggle::Marked
        }
    }

    pub(crate) fn unmark(&mut self, task: &TaskId) {
        self.marked.retain(|marked| marked != task);
    }

    pub(crate) fn clear(&mut self) {
        self.marked.clear();
    }

    /// Drops the marks of tasks `list` no longer shows, such as a task closed meanwhile.
    pub(crate) fn retain_listed(&mut self, list: &TaskList) {
        let listed = Self::tasks(list).map(|task| &task.id).collect::<Vec<_>>();
        self.marked.retain(|marked| listed.contains(&marked));
    }

    /// The marked tasks in the list's order, the order the session takes them in.
    pub(crate) fn listed<'list>(&self, list: &'list TaskList) -> Vec<&'list TaskSummary> {
        Self::tasks(list)
            .filter(|task| self.contains(&task.id))
            .collect()
    }

    fn tasks(list: &TaskList) -> impl Iterator<Item = &TaskSummary> {
        list.lines.iter().filter_map(|line| match line {
            TaskLine::Task { task, .. } => Some(task),
            TaskLine::Group { .. } => None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(text: &str) -> TaskId {
        TaskId::try_new(text).unwrap()
    }

    fn list(ids: &[&str]) -> TaskList {
        TaskList {
            lines: ids
                .iter()
                .map(|text| TaskLine::Task {
                    task: TaskSummary {
                        id: id(text),
                        title: String::new(),
                        priority: None,
                        effort: None,
                        running: false,
                        waiting: false,
                    },
                    depth: 0,
                    dependent: false,
                })
                .collect(),
            hidden: 0,
        }
    }

    fn listed_ids(marks: &TaskMarks, list: &TaskList) -> Vec<String> {
        marks
            .listed(list)
            .into_iter()
            .map(|task| task.id.to_string())
            .collect()
    }

    #[test]
    fn marks_stop_at_the_session_limit_until_one_is_removed() {
        let mut marks = TaskMarks::new(2);

        assert_eq!(marks.toggle(&id("AB-0001")), TaskMarkToggle::Marked);
        marks.mark(&id("AB-0002"));
        assert!(marks.is_full());
        assert_eq!(marks.toggle(&id("AB-0003")), TaskMarkToggle::Full);
        marks.mark(&id("AB-0003"));
        assert_eq!(marks.len(), 2);

        assert_eq!(marks.toggle(&id("AB-0001")), TaskMarkToggle::Unmarked);
        assert_eq!(marks.toggle(&id("AB-0003")), TaskMarkToggle::Marked);
        assert!(marks.contains(&id("AB-0003")));
    }

    #[test]
    fn marking_a_marked_task_again_keeps_it_marked() {
        let mut marks = TaskMarks::new(2);

        marks.mark(&id("AB-0001"));
        marks.mark(&id("AB-0001"));

        assert_eq!(marks.len(), 1);
    }

    #[test]
    fn the_session_takes_the_marked_tasks_in_the_lists_order() {
        let list = list(&["AB-0001", "AB-0002", "AB-0003"]);
        let mut marks = TaskMarks::new(8);

        marks.mark(&id("AB-0003"));
        marks.mark(&id("AB-0001"));

        assert_eq!(listed_ids(&marks, &list), ["AB-0001", "AB-0003"]);
    }

    #[test]
    fn a_task_the_list_no_longer_shows_loses_its_mark() {
        let mut marks = TaskMarks::new(2);
        marks.mark(&id("AB-0001"));
        marks.mark(&id("AB-0002"));

        marks.retain_listed(&list(&["AB-0002", "AB-0003"]));

        assert!(!marks.contains(&id("AB-0001")));
        assert_eq!(marks.toggle(&id("AB-0003")), TaskMarkToggle::Marked);
    }
}
