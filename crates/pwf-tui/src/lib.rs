//! Interactive frontend; task and note operations use the resident server.

mod app;
mod backend;
mod browser;
mod draft;
mod draft_file;
mod feed;
mod group_picker;
mod grouping_review;
mod keymap;
mod nvim_editor;
mod references;
mod runtime;
pub mod session_dispatcher;
mod text_input;
mod view;
mod view_state;

#[cfg(test)]
mod test_support;

use std::str::FromStr;

use anyhow::Result;
use pwf_models::{project::ProjectId, task::TaskId};

#[derive(Debug, clap::Args)]
pub struct Arguments {
    /// Initially show this project's records, or edit this task inline among its project's
    /// tasks with the same status; otherwise infer the project from the working directory.
    /// Outside registered task and session directories, show every active project.
    #[arg(value_name = "PROJECT|TASK")]
    pub target: Option<StartupTarget>,
}

/// What the frontend shows first. Project IDs are letters only and task IDs end in digits, so
/// one argument names either without ambiguity.
#[derive(Debug, Clone)]
pub enum StartupTarget {
    Project(ProjectId),
    Task(TaskId),
}

impl FromStr for StartupTarget {
    type Err = String;

    fn from_str(raw: &str) -> Result<Self, Self::Err> {
        if let Ok(id) = raw.parse::<TaskId>() {
            return Ok(Self::Task(id));
        }
        raw.parse::<ProjectId>().map(Self::Project).map_err(|_| {
            format!("{raw:?} is neither a project ID such as PWF nor a task ID such as PWF-0001")
        })
    }
}

/// Runs until the user quits, restoring the terminal on normal and error exits.
/// The binary edge must verify that stdin and stdout are interactive terminals first.
pub async fn run(arguments: Arguments) -> Result<()> {
    runtime::run(arguments.target).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn startup_target_tells_projects_from_tasks() {
        assert!(matches!("foo".parse(), Ok(StartupTarget::Project(id)) if id.as_ref() == "FOO"));
        assert!(matches!("foo1".parse(), Ok(StartupTarget::Task(id)) if id.as_ref() == "FOO-0001"));
        assert!(matches!("FOO-0012".parse(), Ok(StartupTarget::Task(_))));
        assert!("foo-bar".parse::<StartupTarget>().is_err());
    }
}
