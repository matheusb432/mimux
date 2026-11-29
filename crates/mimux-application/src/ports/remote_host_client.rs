use mimux_models::{
    ProjectId, ProjectPath, RemoteHost, RemoteHostFailureKind, ScratchSessionBase, SessionName,
    UploadFileBytes, UploadFileName,
    files::AbsoluteFilePath,
    terminal::{TerminalVisibility, dimensions::TerminalDimensions},
};
use thiserror::Error;

use super::{TerminalClientError, TerminalSession};

/// Sessions and the Mimux installation on other hosts, reached through each host's own Mimux.
pub trait RemoteHostClient: Clone + Send + Sync + 'static {
    /// Lists the sessions the host's own Mimux runs.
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
    ) -> impl Future<Output = Result<(), RemoteHostCommandError>> + Send;

    /// Starts a session outside every project through the host's own Mimux, which places it in
    /// `directory` there or else the home directory there and names it after `base`; returns
    /// the name it took.
    fn start_scratch_session(
        &self,
        host: &RemoteHost,
        base: &ScratchSessionBase,
        directory: Option<&ProjectPath>,
    ) -> impl Future<Output = Result<SessionName, RemoteScratchSessionError>> + Send;

    /// Ends the host's session through its own Mimux, which also closes its saved tabs there;
    /// false when the host has neither.
    fn delete_session(
        &self,
        host: &RemoteHost,
        session: &SessionName,
    ) -> impl Future<Output = Result<bool, RemoteHostCommandError>> + Send;

    /// Writes a file into the current upload destination of the host's project with the same ID
    /// through the host's own Mimux, which creates the destination and numbers a taken name
    /// there; returns the file's absolute path on the host.
    fn upload_project_file(
        &self,
        host: &RemoteHost,
        project: &ProjectId,
        file_name: &UploadFileName,
        file_bytes: &UploadFileBytes,
    ) -> impl Future<Output = Result<AbsoluteFilePath, RemoteProjectUploadError>> + Send;
}

/// Terminals on other hosts, which their own Mimux shows.
pub trait RemoteTerminalClient: Clone + Send + Sync + 'static {
    /// Attaches a terminal to the host's session as the host's own Mimux attaches its clients; a
    /// `Hidden` attachment starts without sizing the session there.
    ///
    /// # Errors
    ///
    /// Returns an error when the host or its Mimux does not open the terminal.
    fn open(
        &self,
        host: &RemoteHost,
        session: &SessionName,
        dimensions: TerminalDimensions,
        visibility: TerminalVisibility,
    ) -> Result<Box<dyn TerminalSession>, TerminalClientError>;
}

/// `ssh` reaching no host for a command: how it failed, which tells why the host does not answer,
/// and why, for the user.
#[derive(Debug, Error)]
#[error("{reason}")]
pub struct RemoteHostUnreachable {
    pub failure: RemoteHostFailureKind,
    pub reason: String,
}

/// Why another host's Mimux did not carry out a command. Each message explains it for the user.
#[derive(Debug, Error)]
pub enum RemoteHostCommandError {
    #[error(transparent)]
    Unreachable(RemoteHostUnreachable),
    /// The host has no checkout of the project, or no active project with its ID, which its Mimux
    /// answers alike.
    #[error("{0}")]
    CheckoutMissing(String),
    #[error(transparent)]
    Failed(anyhow::Error),
}

/// Why another host's Mimux did not start a session outside every project. Each message explains
/// it for the user.
#[derive(Debug, Error)]
pub enum RemoteScratchSessionError {
    /// The host's Mimux refused the session, such as for a directory missing there.
    #[error("{0}")]
    Refused(String),
    /// The host has no Mimux, or one that predates what the request asks of it.
    #[error("{0}")]
    Unsupported(String),
    /// Neither the host nor its Mimux server answered.
    #[error("{0}")]
    Unavailable(String),
    #[error(transparent)]
    Failed(anyhow::Error),
}

/// Why another host's Mimux did not store an upload. Each message explains it for the user.
#[derive(Debug, Error)]
pub enum RemoteProjectUploadError {
    /// The host has no project with the ID.
    #[error("{0}")]
    NotFound(String),
    /// The host's project or destination refused the file, such as a paused project.
    #[error("{0}")]
    Refused(String),
    /// The host has no Mimux, or one that predates uploads from standard input.
    #[error("{0}")]
    Unsupported(String),
    #[error(transparent)]
    Unreachable(RemoteHostUnreachable),
    /// The host's Mimux server is not running, or the host did not finish the upload in time.
    #[error("{0}")]
    Unavailable(String),
    #[error(transparent)]
    Failed(anyhow::Error),
}
