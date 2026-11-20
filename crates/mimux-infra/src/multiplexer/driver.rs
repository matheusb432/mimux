//! Command vocabulary that differs between supported multiplexer executables.

use std::{path::Path, process::Command};

use mimux_application::ports::TerminalSession;
use mimux_models::{
    ProjectPath, SessionName,
    caller_session_environment::NESTED_MULTIPLEXER_VARIABLES,
    files::AbsolutePath,
    terminal::{TerminalCell, TerminalVisibility},
};

use super::{
    MultiplexerError,
    adapter::{AttachmentRequest, open_pty_attachment},
    output_failure, run_bounded,
    server_start::MultiplexerServerStart,
};
use crate::child_process_log::ChildProcessVerbosity;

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

    /// Opens one stream's attachment to an existing session; by default, the client
    /// [`attach_args`](Self::attach_args) names in a PTY of its own.
    fn open_attachment(
        &self,
        request: AttachmentRequest<'_>,
    ) -> anyhow::Result<Box<dyn TerminalSession>> {
        open_pty_attachment(self, &request)
    }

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

    /// Whether [`suspend_client`](Self::suspend_client) stops drawing to a client, which then
    /// repaints its screen and modes once its process receives `SIGCONT`.
    const SUSPENDS_CLIENTS: bool = false;

    /// Stops drawing to the attached client on `client_tty` until its process receives
    /// `SIGCONT`.
    fn suspend_client(&self, _client_tty: &Path) -> anyhow::Result<()> {
        anyhow::bail!("{} cannot suspend its clients", Self::LABEL)
    }

    /// Redraws the whole screen of the attached client on `client_tty`, which a driver that
    /// [suspends clients](Self::SUSPENDS_CLIENTS) can do.
    fn redraw_client(&self, _client_tty: &Path) -> anyhow::Result<()> {
        anyhow::bail!("{} cannot redraw its clients", Self::LABEL)
    }

    /// Attaches the calling terminal to a session, creating it in `directory` when absent.
    fn attach_or_create(
        &self,
        server_start: MultiplexerServerStart,
        name: &SessionName,
        directory: &Path,
    ) -> Result<(), MultiplexerError>;

    /// Readies the multiplexer for a session that is about to be created; by default nothing is
    /// needed.
    fn prepare_session_creation(&self) {}

    /// Creates a detached session whose first pane starts in `directory`, returning what failed
    /// otherwise.
    fn create_session(
        &self,
        server_start: MultiplexerServerStart,
        name: &SessionName,
        directory: &ProjectPath,
    ) -> Result<(), String>;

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
        for name in NESTED_MULTIPLEXER_VARIABLES {
            command.env_remove(name);
        }
        command
    }
}

#[cfg(test)]
mod tests {
    use mimux_models::caller_session_environment::NESTED_MULTIPLEXER_VARIABLES;

    use super::MultiplexerDriver as _;
    use crate::tmux::Tmux;

    #[test]
    fn commands_drop_nested_session_identity() {
        let command = Tmux::default().command(None);
        let removed = command
            .get_envs()
            .filter(|(_, value)| value.is_none())
            .map(|(name, _)| name.to_string_lossy().into_owned())
            .collect::<Vec<_>>();

        for name in NESTED_MULTIPLEXER_VARIABLES {
            assert!(removed.iter().any(|removed| removed == name), "{name} kept");
        }
    }
}
