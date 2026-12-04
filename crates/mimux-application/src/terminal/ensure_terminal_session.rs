use std::sync::Arc;

use mimux_models::{
    HostSession, ProjectId, ProjectPath, RemoteHost, RemoteHostListing, RemoteHostSessions,
    RemoteHostUnavailable, SessionName, TerminalShellLifecycle, find_project_session_owner,
};
use thiserror::Error;

use crate::{
    ports::{
        FileSystemError, FileSystemProbe, RemoteHostClient, RemoteHostCommandError, TerminalClient,
        TerminalClientError, app_db::AppDb,
    },
    projects::project_store::ProjectReadStore as _,
    terminal::{
        DirectoryPresenceError, present_directory,
        remote_host_admission::{self, RemoteHostAdmissionError},
    },
};

#[derive(Debug, Error)]
pub enum EnsureTerminalSessionError {
    #[error("no active project owns session {0}")]
    SessionNotManaged(SessionName),
    #[error("{0} is not a configured remote host")]
    UnknownHost(RemoteHost),
    #[error("{} is not answering", .0.host())]
    HostUnavailable(Box<RemoteHostUnavailable>),
    #[error("named session creation requires a multiplexer lifecycle")]
    UnsupportedLifecycle,
    /// The machine that would start the session has no checkout of its project at the catalog's
    /// directory: this one without a host, else the host, whose Mimux refused for it.
    #[error(
        "project {project_id} has no checkout at {directory} on {}",
        .host.as_ref().map_or_else(|| "this machine".to_owned(), ToString::to_string)
    )]
    CheckoutMissing {
        project_id: ProjectId,
        directory: ProjectPath,
        host: Option<RemoteHost>,
    },
    #[error("reading project {project_id}'s directory {directory}")]
    CheckoutUnreadable {
        project_id: ProjectId,
        directory: ProjectPath,
        #[source]
        source: FileSystemError,
    },
    #[error("creating terminal session")]
    Terminal(#[source] TerminalClientError),
    #[error("terminal creation worker failed")]
    Worker(#[source] tokio::task::JoinError),
    #[error("ensuring remote terminal session")]
    Remote(#[source] anyhow::Error),
    #[error(transparent)]
    Unexpected(#[from] anyhow::Error),
}

/// Ensures an active project's named session exists, without changing saved tab intent.
///
/// Ownership and the working directory come from the server's project catalog, and the directory
/// must exist on the machine that starts the session. Existing sessions and concurrent creation
/// satisfy the request, so a lost reply can be retried. A host the latest of `remote_hosts` holds
/// as not answering is refused without contacting it, and a remote result carries the confirmed
/// listing for the server to publish immediately.
#[cqrsy::command]
pub async fn execute(
    session: HostSession,
    db: &impl AppDb,
    lifecycle: &TerminalShellLifecycle,
    terminal: Arc<dyn TerminalClient>,
    file_system: &impl FileSystemProbe,
    remote_hosts: &[RemoteHostSessions],
    remote: &impl RemoteHostClient,
) -> Result<Option<RemoteHostSessions>, EnsureTerminalSessionError> {
    if let Some(host) = session.host() {
        remote_host_admission::admit(host, remote_hosts)?;
    } else if matches!(lifecycle, TerminalShellLifecycle::Shell) {
        return Err(EnsureTerminalSessionError::UnsupportedLifecycle);
    }

    let projects = db.projects().list(db).await?;
    let active_projects = projects
        .iter()
        .filter(|project| project.is_active())
        .collect::<Vec<_>>();
    let (project, _) = find_project_session_owner(&active_projects, session.name(), |project| {
        project.mux_session_name()
    })
    .ok_or_else(|| EnsureTerminalSessionError::SessionNotManaged(session.name().clone()))?;

    if let Some(host) = session.host() {
        let mut sessions = remote
            .list_sessions(host)
            .await
            .map_err(EnsureTerminalSessionError::Remote)?;
        if !sessions.contains(session.name()) {
            match remote
                .create_project_session(host, project.id(), session.name())
                .await
            {
                Ok(()) => sessions.push(session.name().clone()),
                Err(RemoteHostCommandError::CheckoutMissing(_)) => {
                    return Err(EnsureTerminalSessionError::CheckoutMissing {
                        project_id: project.id().clone(),
                        directory: project.path().clone(),
                        host: Some(host.clone()),
                    });
                }
                Err(error) => {
                    // SSH exposes process failures without a typed AlreadyExists result. A second
                    // listing distinguishes a racing creator (or a lost reply) from a failed
                    // creation.
                    sessions = match remote.list_sessions(host).await {
                        Ok(sessions) if sessions.contains(session.name()) => sessions,
                        _ => return Err(EnsureTerminalSessionError::Remote(error.into())),
                    };
                }
            }
        }
        return Ok(Some(RemoteHostSessions {
            connection: mimux_models::RemoteHostConnection::default(),
            host: host.clone(),
            listing: RemoteHostListing::Running(sessions),
            wake: mimux_models::RemoteHostWake::default(),
            wakeable_hosts: Vec::new(),
        }));
    }

    let directory =
        present_directory(file_system, project.path().clone()).map_err(|error| match error {
            DirectoryPresenceError::Missing(directory) => {
                EnsureTerminalSessionError::CheckoutMissing {
                    project_id: project.id().clone(),
                    directory,
                    host: None,
                }
            }
            DirectoryPresenceError::Unreadable { directory, source } => {
                EnsureTerminalSessionError::CheckoutUnreadable {
                    project_id: project.id().clone(),
                    directory,
                    source,
                }
            }
        })?;
    let name = session.name().clone();
    match tokio::task::spawn_blocking(move || terminal.create(&name, &directory))
        .await
        .map_err(EnsureTerminalSessionError::Worker)?
    {
        Ok(()) | Err(TerminalClientError::AlreadyExists { .. }) => Ok(None),
        Err(error) => Err(EnsureTerminalSessionError::Terminal(error)),
    }
}

impl From<RemoteHostAdmissionError> for EnsureTerminalSessionError {
    fn from(error: RemoteHostAdmissionError) -> Self {
        match error {
            RemoteHostAdmissionError::UnknownHost(host) => Self::UnknownHost(host),
            RemoteHostAdmissionError::HostUnavailable(unavailable) => {
                Self::HostUnavailable(unavailable)
            }
        }
    }
}
