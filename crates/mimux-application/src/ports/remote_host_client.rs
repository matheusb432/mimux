use mimux_models::{
    ProjectId, RemoteHost, ScratchSessionBase, SessionName,
    terminal::dimensions::TerminalDimensions,
};

use super::{TerminalClientError, TerminalSession};

/// Tmux sessions and the Mimux installation on other hosts.
pub trait RemoteHostClient: Clone + Send + Sync + 'static {
    /// Lists the host's tmux sessions; a host without a tmux server has none.
    fn list_sessions(
        &self,
        host: &RemoteHost,
    ) -> impl Future<Output = anyhow::Result<Vec<SessionName>>> + Send;

    /// Creates a project's session through the host's own Mimux, which places it in the
    /// project's directory there.
    fn create_project_session(
        &self,
        host: &RemoteHost,
        project: &ProjectId,
        session: &SessionName,
    ) -> impl Future<Output = anyhow::Result<()>> + Send;

    /// Starts a session outside every project through the host's own Mimux, which places it in
    /// the home directory there and names it after `base`; returns the name it took.
    fn start_scratch_session(
        &self,
        host: &RemoteHost,
        base: &ScratchSessionBase,
    ) -> impl Future<Output = anyhow::Result<SessionName>> + Send;

    /// Ends the host's session through its own Mimux, which also closes its saved tabs there;
    /// false when the host has neither.
    fn delete_session(
        &self,
        host: &RemoteHost,
        session: &SessionName,
    ) -> impl Future<Output = anyhow::Result<bool>> + Send;

    /// Attaches a terminal to the host's session.
    ///
    /// # Errors
    ///
    /// Returns an error when the attachment process cannot start.
    fn open(
        &self,
        host: &RemoteHost,
        session: &SessionName,
        dimensions: TerminalDimensions,
    ) -> Result<Box<dyn TerminalSession>, TerminalClientError>;
}
