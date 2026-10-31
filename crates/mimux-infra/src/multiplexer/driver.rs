//! Command vocabulary that differs between supported multiplexer executables.

use std::{path::Path, process::Command};

use mimux_models::{
    ProjectPath, SessionName,
    files::AbsolutePath,
    terminal::{TerminalCell, TerminalVisibility},
};

use super::{output_failure, run_bounded, server_start::MultiplexerServerStart};
use crate::{child_process_log::ChildProcessVerbosity, pty::NESTED_MULTIPLEXER_ENVIRONMENT};

/// Builds and interprets one multiplexer's commands for [`super::MultiplexerAdapter`].
pub(crate) trait MultiplexerDriver: Clone + Send + Sync + 'static {
    /// Names the multiplexer in configuration, logs, and errors.
    const LABEL: &'static str;
    /// Prints the version without contacting a server.
    const VERSION_FLAG: &'static str;

    fn executable(&self) -> &str;

    /// Reports whether the multiplexer's command line can address `name`.
    fn addresses(_name: &SessionName) -> bool {
        true
    }

    /// Lists the raw names of running sessions.
    fn list_session_names(&self) -> Result<Vec<String>, String>;

    fn session_exists(&self, name: &SessionName) -> Result<bool, String> {
        Ok(self
            .list_session_names()?
            .iter()
            .any(|raw| raw == name.as_ref()))
    }

    /// Finds the working directory of the session's focused pane.
    fn session_working_directory(&self, name: &SessionName) -> anyhow::Result<AbsolutePath>;

    /// Finds the working directory of the session's pane drawn at `cell`, or none when no pane
    /// is drawn there.
    ///
    /// By default every cell shows the focused pane.
    fn cell_working_directory(
        &self,
        name: &SessionName,
        _cell: TerminalCell,
    ) -> anyhow::Result<Option<AbsolutePath>> {
        self.session_working_directory(name).map(Some)
    }

    /// Attaches a client to an existing session without ever creating one.
    fn attach_args(name: &SessionName, visibility: TerminalVisibility) -> Vec<String>;

    /// Changes whether the attached client on `client_tty` sizes the windows it shows.
    ///
    /// By default every client keeps sizing its windows.
    fn set_client_visibility(
        &self,
        _client_tty: &Path,
        _visibility: TerminalVisibility,
    ) -> anyhow::Result<()> {
        Ok(())
    }

    /// Attaches the calling terminal to a session, creating it when absent.
    fn attach_or_create_command(
        &self,
        server_start: MultiplexerServerStart,
        name: &SessionName,
    ) -> Command;

    /// Creates a detached session whose first pane starts in `directory`.
    fn create_session_command(
        &self,
        server_start: MultiplexerServerStart,
        name: &SessionName,
        directory: &ProjectPath,
    ) -> Command;

    fn delete_session_command(&self, name: &SessionName) -> Command;

    fn delete_session(&self, name: &SessionName) -> anyhow::Result<bool> {
        if !self.session_exists(name).map_err(anyhow::Error::msg)? {
            return Ok(false);
        }
        let output = run_bounded(
            Self::LABEL,
            &mut self.delete_session_command(name),
            ChildProcessVerbosity::Info,
        )
        .map_err(anyhow::Error::msg)?;
        anyhow::ensure!(
            output.status.success(),
            "{}",
            output_failure(Self::LABEL, "delete session", &output)
        );
        Ok(true)
    }

    /// Starts a command with the caller's nested-session variables removed.
    fn command(&self, server_start: Option<MultiplexerServerStart>) -> Command {
        let mut command = match server_start {
            Some(server_start) => server_start.command(Self::LABEL, self.executable()),
            None => Command::new(self.executable()),
        };
        // Inside a multiplexer pane, these would redirect commands to the caller's own session.
        for name in NESTED_MULTIPLEXER_ENVIRONMENT {
            command.env_remove(name);
        }
        command
    }
}

#[cfg(test)]
mod tests {
    use super::MultiplexerDriver as _;
    use crate::{pty::NESTED_MULTIPLEXER_ENVIRONMENT, tmux::Tmux};

    #[test]
    fn commands_drop_nested_session_identity() {
        let command = Tmux::default().command(None);
        let removed = command
            .get_envs()
            .filter(|(_, value)| value.is_none())
            .map(|(name, _)| name.to_string_lossy().into_owned())
            .collect::<Vec<_>>();

        for name in NESTED_MULTIPLEXER_ENVIRONMENT {
            assert!(removed.iter().any(|removed| removed == name), "{name} kept");
        }
    }
}
