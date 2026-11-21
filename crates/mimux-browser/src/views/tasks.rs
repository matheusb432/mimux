//! The tasks module's views: a project's open pwf tasks in a sheet over its workspace's terminal,
//! where a task opens to read and starts an agent on it, and held tasks are marked to start
//! several in one session.

mod session_choices;
mod session_choices_control;
mod session_choices_form;
mod start_task;
mod task_changes_feed;
mod task_detail;
pub(crate) mod task_lines;
pub(crate) mod task_list;
mod task_markdown;
mod task_marks;
mod task_session_panel;
mod task_session_start;
pub(crate) mod tasks_sheet;
