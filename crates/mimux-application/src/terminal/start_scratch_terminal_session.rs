use std::sync::Arc;

use mimux_models::{
    ProjectId, ProjectPath, RemoteHost, RemoteHostListing, RemoteHostSessions, ScratchSessionBase,
    SessionName, TerminalShellLifecycle, find_project_session_owner,
};
use thiserror::Error;

use crate::{
    ports::{
        FileSystemError, FileSystemProbe, RemoteHostClient, TerminalClient, TerminalClientError,
        app_db::AppDb,
    },
    projects::project_store::ProjectReadStore as _,
    terminal::{
        NewSessionDirectoryError, SESSION_CREATION_ATTEMPTS_MAX, SessionCreationError,
        create_first_free_session, live_session_names, scratch_session_directory,
    },
};

#[derive(Debug)]
pub struct StartScratchTerminalSession {
    pub base: ScratchSessionBase,
    pub machine: ScratchSessionMachine,
}

/// Where a scratch session starts.
#[derive(Debug)]
pub enum ScratchSessionMachine {
    /// This machine, in `directory` or else the home directory.
    Local { directory: Option<ProjectPath> },
    /// A configured host, in the home directory there.
    Remote(RemoteHost),
}

#[derive(Debug)]
pub struct StartedScratchTerminalSession {
    pub session_name: SessionName,
    /// The host's listing that shows the new session, for the server to publish at once.
    pub observation: Option<RemoteHostSessions>,
}

#[derive(Debug, Error)]
pub enum StartScratchTerminalSessionError {
    #[error("{0} is not a configured remote host")]
    UnknownHost(RemoteHost),
    #[error("named session creation requires a multiplexer lifecycle")]
    UnsupportedLifecycle,
    #[error("the directory {0} does not exist")]
    DirectoryNotFound(ProjectPath),
    #[error("reading the directory {directory}")]
    DirectoryUnreadable {
        directory: ProjectPath,
        #[source]
        source: FileSystemError,
    },
    #[error("the server knows no home directory for a new session")]
    HomeUnavailable,
    #[error("project {project} owns the sessions named after {base}")]
    BaseOwned {
        project: ProjectId,
        base: ScratchSessionBase,
    },
    #[error("other sessions took every name tried for a new {0} session")]
    NamesTaken(ScratchSessionBase),
    #[error("creating terminal session")]
    Terminal(#[source] TerminalClientError),
    #[error("terminal creation worker failed")]
    Worker(#[source] tokio::task::JoinError),
    #[error("starting a scratch session on its host")]
    Remote(#[source] anyhow::Error),
    #[error(transparent)]
    Unexpected(#[from] anyhow::Error),
}

/// Starts a session outside every project on this machine, in the directory the command names or
/// else the home directory, or through a configured host's own Mimux in that host's home
/// directory, under the first name of `base` that no running session or active project holds.
/// Saved tabs are unaffected.
#[cqrsy::command]
pub async fn execute(
    command: StartScratchTerminalSession,
    db: &impl AppDb,
    lifecycle: &TerminalShellLifecycle,
    terminal: Arc<dyn TerminalClient>,
    file_system: &impl FileSystemProbe,
    configured_hosts: &[RemoteHost],
    remote: &impl RemoteHostClient,
) -> Result<StartedScratchTerminalSession, StartScratchTerminalSessionError> {
    let StartScratchTerminalSession { base, machine } = command;
    let directory = match machine {
        ScratchSessionMachine::Local { directory } => directory,
        ScratchSessionMachine::Remote(host) => {
            return start_remote(base, host, configured_hosts, remote).await;
        }
    };
    if matches!(lifecycle, TerminalShellLifecycle::Shell) {
        return Err(StartScratchTerminalSessionError::UnsupportedLifecycle);
    }

    let projects = db.projects().list(db).await?;
    let active_projects = projects
        .iter()
        .filter(|project| project.is_active())
        .collect::<Vec<_>>();
    let owner = |name: &SessionName| {
        find_project_session_owner(&active_projects, name, |project| project.mux_session_name())
            .map(|(project, _)| project.id().clone())
    };
    if let Some(project) = owner(base.as_session_name()) {
        return Err(StartScratchTerminalSessionError::BaseOwned { project, base });
    }
    let directory = scratch_session_directory(file_system, directory)?;
    let live = live_session_names(&terminal).await?;
    let candidates = base.free_session_names(
        &active_projects,
        |project| project.mux_session_name(),
        &live,
        SESSION_CREATION_ATTEMPTS_MAX,
    );
    match create_first_free_session(&terminal, candidates, &directory).await? {
        Some(session_name) => Ok(StartedScratchTerminalSession {
            session_name,
            observation: None,
        }),
        None => Err(StartScratchTerminalSessionError::NamesTaken(base)),
    }
}

/// Starts the session through the host's own Mimux and reads the host's listing that shows it.
async fn start_remote(
    base: ScratchSessionBase,
    host: RemoteHost,
    configured_hosts: &[RemoteHost],
    remote: &impl RemoteHostClient,
) -> Result<StartedScratchTerminalSession, StartScratchTerminalSessionError> {
    if !configured_hosts.contains(&host) {
        return Err(StartScratchTerminalSessionError::UnknownHost(host));
    }
    let session_name = remote
        .start_scratch_session(&host, &base)
        .await
        .map_err(StartScratchTerminalSessionError::Remote)?;
    // The session exists either way; a failed listing only delays its publication.
    let observation = remote
        .list_sessions(&host)
        .await
        .ok()
        .filter(|sessions| sessions.contains(&session_name))
        .map(|sessions| RemoteHostSessions {
            connection: mimux_models::RemoteHostConnection::default(),
            host,
            listing: RemoteHostListing::Running(sessions),
        });
    Ok(StartedScratchTerminalSession {
        session_name,
        observation,
    })
}

impl From<SessionCreationError> for StartScratchTerminalSessionError {
    fn from(error: SessionCreationError) -> Self {
        match error {
            SessionCreationError::Terminal(error) => Self::Terminal(error),
            SessionCreationError::Worker(error) => Self::Worker(error),
        }
    }
}

impl From<NewSessionDirectoryError> for StartScratchTerminalSessionError {
    fn from(error: NewSessionDirectoryError) -> Self {
        match error {
            NewSessionDirectoryError::NotFound(directory) => Self::DirectoryNotFound(directory),
            NewSessionDirectoryError::Unreadable { directory, source } => {
                Self::DirectoryUnreadable { directory, source }
            }
            NewSessionDirectoryError::HomeUnavailable => Self::HomeUnavailable,
        }
    }
}
