//! What a session's tool companion types to start its tool.

use crate::{
    ProjectId, ProjectPath,
    terminal::{TerminalCommandLine, TerminalCommandLineError, shell_word},
    terminal_activity::TerminalTool,
};

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum TerminalToolLaunch {
    /// pwf's terminal UI on the project's tasks.
    Pwf { project: ProjectId },
    /// gtl's terminal UI on the changes of a project gtl manages.
    GtlProject { project: ProjectId },
    /// gtl's terminal UI on the repository of the project's directory, for a project gtl does
    /// not manage.
    GtlDirectory { directory: ProjectPath },
}

impl TerminalToolLaunch {
    #[must_use]
    pub const fn tool(&self) -> TerminalTool {
        match self {
            Self::Pwf { .. } => TerminalTool::Pwf,
            Self::GtlProject { .. } | Self::GtlDirectory { .. } => TerminalTool::Gtl,
        }
    }

    /// The line a shell runs, which replaces the shell with the tool, so the tool's terminal ends
    /// when the tool quits; gtl without a project changes into the project's directory first.
    ///
    /// # Errors
    ///
    /// Returns an error when the project's directory makes the line too long or holds a control
    /// character.
    pub fn command_line(&self) -> Result<TerminalCommandLine, TerminalCommandLineError> {
        match self {
            Self::Pwf { project } => Ok(TerminalCommandLine::from_plain_words(&[
                "exec",
                "pwf",
                "tui",
                project.as_ref(),
            ])),
            Self::GtlProject { project } => Ok(TerminalCommandLine::from_plain_words(&[
                "exec",
                "git-tools",
                "tui",
                "--id",
                project.as_ref(),
            ])),
            Self::GtlDirectory { directory } => TerminalCommandLine::try_new(format!(
                "cd {} && exec git-tools tui",
                shell_word(&directory.to_string())
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::terminal::TERMINAL_COMMAND_LINE_BYTES_MAX;

    fn directory(path: &str) -> ProjectPath {
        ProjectPath::try_new(PathBuf::from(path)).unwrap()
    }

    #[test]
    fn each_launch_types_its_tools_command_for_the_project() {
        let project = ProjectId::try_new("mux".to_owned()).unwrap();
        for (launch, line, tool) in [
            (
                TerminalToolLaunch::Pwf {
                    project: project.clone(),
                },
                "exec pwf tui MUX",
                TerminalTool::Pwf,
            ),
            (
                TerminalToolLaunch::GtlProject { project },
                "exec git-tools tui --id MUX",
                TerminalTool::Gtl,
            ),
            (
                TerminalToolLaunch::GtlDirectory {
                    directory: directory("/home/ana/my notes"),
                },
                "cd '/home/ana/my notes' && exec git-tools tui",
                TerminalTool::Gtl,
            ),
        ] {
            assert_eq!(launch.command_line().unwrap().as_ref(), line);
            assert_eq!(launch.tool(), tool);
        }
    }

    #[test]
    fn a_directory_past_the_pane_input_bound_is_refused() {
        let launch = TerminalToolLaunch::GtlDirectory {
            directory: directory(&format!("/{}", "d".repeat(TERMINAL_COMMAND_LINE_BYTES_MAX))),
        };
        assert_eq!(
            launch.command_line(),
            Err(TerminalCommandLineError::TooLong)
        );
    }
}
