use std::sync::Arc;

use mimux_models::{
    HostSession, RemoteHost, RemoteHostListing, RemoteHostSessions, SessionName,
    TerminalShellLifecycle, find_project_session_owner,
};
use thiserror::Error;

use crate::{
    ports::{RemoteHostClient, TerminalClient, TerminalClientError, app_db::AppDb},
    projects::project_store::ProjectReadStore as _,
};

#[derive(Debug, Error)]
pub enum EnsureTerminalSessionError {
    #[error("no active project owns session {0}")]
    SessionNotManaged(SessionName),
    #[error("{0} is not a configured remote host")]
    UnknownHost(RemoteHost),
    #[error("named session creation requires a multiplexer lifecycle")]
    UnsupportedLifecycle,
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
/// Ownership and the working directory come from the server's project catalog. Existing
/// sessions and concurrent creation satisfy the request, so a lost reply can be retried.
/// A remote result carries the confirmed listing for the server to publish immediately.
#[cqrsy::command]
pub async fn execute(
    session: HostSession,
    db: &impl AppDb,
    lifecycle: &TerminalShellLifecycle,
    terminal: Arc<dyn TerminalClient>,
    configured_hosts: &[RemoteHost],
    remote: &impl RemoteHostClient,
) -> Result<Option<RemoteHostSessions>, EnsureTerminalSessionError> {
    if let Some(host) = session.host() {
        if !configured_hosts.contains(host) {
            return Err(EnsureTerminalSessionError::UnknownHost(host.clone()));
        }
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
            if let Err(error) = remote
                .create_project_session(host, project.id(), session.name())
                .await
            {
                // SSH exposes process failures without a typed AlreadyExists result. A second
                // listing distinguishes a racing creator (or a lost reply) from a failed creation.
                sessions = match remote.list_sessions(host).await {
                    Ok(sessions) if sessions.contains(session.name()) => sessions,
                    _ => return Err(EnsureTerminalSessionError::Remote(error.into())),
                };
            } else {
                sessions.push(session.name().clone());
            }
        }
        return Ok(Some(RemoteHostSessions {
            connection: mimux_models::RemoteHostConnection::default(),
            host: host.clone(),
            listing: RemoteHostListing::Running(sessions),
            wake: mimux_models::RemoteHostWake::default(),
        }));
    }

    let directory = project.path().clone();
    let name = session.name().clone();
    match tokio::task::spawn_blocking(move || terminal.create(&name, &directory))
        .await
        .map_err(EnsureTerminalSessionError::Worker)?
    {
        Ok(()) | Err(TerminalClientError::AlreadyExists { .. }) => Ok(None),
        Err(error) => Err(EnsureTerminalSessionError::Terminal(error)),
    }
}
