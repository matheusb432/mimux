//! Starts or raises the desktop window that shows the diff tabs `gtl diff` opens, through the
//! command the module's host supplies.

use std::path::PathBuf;

#[derive(Debug, thiserror::Error)]
pub(crate) enum OpenDiffWindowError {
    #[error("no diff window is configured")]
    NotConfigured,
    #[error("{} is not installed", .0.display())]
    NotInstalled(PathBuf),
    #[error("failed to start the diff window")]
    Start(#[source] std::io::Error),
}

/// How the module starts the window that shows its diff tabs. A running window raises itself on a
/// focused open and keeps its state on a background one.
#[derive(Clone, Debug)]
pub struct DiffWindowCommand {
    /// Programs that run the window in turn, such as `systemd-run --user --scope --`, which
    /// keeps the window out of the server's own process group.
    wrapper: Vec<String>,
    program: PathBuf,
    arguments: Vec<String>,
    background_arguments: Vec<String>,
}

impl DiffWindowCommand {
    /// Runs `program` with `arguments`, adding `background_arguments` when the window should not
    /// take the focus.
    #[must_use]
    pub const fn new(
        program: PathBuf,
        arguments: Vec<String>,
        background_arguments: Vec<String>,
    ) -> Self {
        Self {
            wrapper: Vec::new(),
            program,
            arguments,
            background_arguments,
        }
    }

    /// Runs the command through `wrapper`, whose first item is the program that runs it.
    #[must_use]
    pub fn wrapped_in(mut self, wrapper: Vec<String>) -> Self {
        self.wrapper = wrapper;
        self
    }

    fn arguments(&self, focus_window: bool) -> Vec<String> {
        let program = self.program.to_string_lossy().into_owned();
        self.wrapper
            .iter()
            .skip(1)
            .cloned()
            .chain((!self.wrapper.is_empty()).then_some(program))
            .chain(self.arguments.iter().cloned())
            .chain(
                (!focus_window)
                    .then(|| self.background_arguments.iter().cloned())
                    .into_iter()
                    .flatten(),
            )
            .collect()
    }

    fn launcher(&self) -> PathBuf {
        self.wrapper
            .first()
            .map_or_else(|| self.program.clone(), PathBuf::from)
    }
}

/// Starts the window, or forwards the focus choice to the running one.
pub(crate) fn open(
    command: Option<&DiffWindowCommand>,
    focus_window: bool,
) -> Result<(), OpenDiffWindowError> {
    let command = command.ok_or(OpenDiffWindowError::NotConfigured)?;
    if !command.program.is_file() {
        return Err(OpenDiffWindowError::NotInstalled(command.program.clone()));
    }
    let arguments = command.arguments(focus_window);
    let arguments: Vec<&str> = arguments.iter().map(String::as_str).collect();
    gtl_infra::detached_process::spawn(&command.launcher(), &arguments)
        .map_err(OpenDiffWindowError::Start)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_background_open_adds_its_arguments_after_the_wrapped_program() {
        let command = DiffWindowCommand::new(
            "/bin/window".into(),
            vec!["git".into()],
            vec!["--background".into()],
        )
        .wrapped_in(vec!["systemd-run".into(), "--scope".into(), "--".into()]);

        assert_eq!(command.launcher(), PathBuf::from("systemd-run"));
        assert_eq!(
            command.arguments(false),
            ["--scope", "--", "/bin/window", "git", "--background"]
        );
        assert_eq!(
            command.arguments(true),
            ["--scope", "--", "/bin/window", "git"]
        );
    }

    #[test]
    fn an_unwrapped_command_runs_its_program_directly() {
        let command = DiffWindowCommand::new("/bin/window".into(), vec!["git".into()], Vec::new());

        assert_eq!(command.launcher(), PathBuf::from("/bin/window"));
        assert_eq!(command.arguments(true), ["git"]);
    }

    #[test]
    fn a_missing_window_program_reports_it_is_not_installed() {
        let command = DiffWindowCommand::new("/nonexistent/window".into(), Vec::new(), Vec::new());

        assert!(matches!(
            open(Some(&command), true),
            Err(OpenDiffWindowError::NotInstalled(_))
        ));
        assert!(matches!(
            open(None, true),
            Err(OpenDiffWindowError::NotConfigured)
        ));
    }
}
