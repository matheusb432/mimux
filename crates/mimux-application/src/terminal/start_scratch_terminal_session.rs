use std::sync::Arc;

use mimux_models::{
    ProjectId, ProjectPath, RemoteHost, RemoteHostListing, RemoteHostSessions, ScratchSessionBase,
    SessionName, TerminalShellLifecycle, find_project_session_owner,
};
use thiserror::Error;

use crate::{
    ports::{RemoteHostClient, TerminalClient, TerminalClientError, app_db::AppDb},
    projects::project_store::ProjectReadStore as _,
};

/// Bounds the names tried when concurrent creators keep taking the chosen one first.
const CREATION_ATTEMPTS_MAX: usize = 4;

#[derive(Debug)]
pub struct StartScratchTerminalSession {
    pub base: ScratchSessionBase,
    /// The configured host to start it on; absent for this machine.
    pub host: Option<RemoteHost>,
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

/// Starts a session outside every project in `home`, or through a configured host's own Mimux in
/// that host's home directory, under the first name of `base` that no running session or active
/// project holds. Saved tabs are unaffected.
#[cqrsy::command]
pub async fn execute(
    command: StartScratchTerminalSession,
    db: &impl AppDb,
    lifecycle: &TerminalShellLifecycle,
    terminal: Arc<dyn TerminalClient>,
    home: &ProjectPath,
    configured_hosts: &[RemoteHost],
    remote: &impl RemoteHostClient,
) -> Result<StartedScratchTerminalSession, StartScratchTerminalSessionError> {
    let StartScratchTerminalSession { base, host } = command;
    if let Some(host) = host {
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
        return Ok(StartedScratchTerminalSession {
            session_name,
            observation,
        });
    }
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
    let live = {
        let terminal = Arc::clone(&terminal);
        tokio::task::spawn_blocking(move || terminal.session_names())
            .await
            .map_err(StartScratchTerminalSessionError::Worker)?
            .map_err(StartScratchTerminalSessionError::Terminal)?
    };
    // Each running session and each project claims at most one candidate.
    let candidates_max = live.len() + active_projects.len() + CREATION_ATTEMPTS_MAX;
    let candidates = base
        .session_names()
        .take(candidates_max)
        .filter(|name| !live.contains(name) && owner(name).is_none())
        .take(CREATION_ATTEMPTS_MAX)
        .collect::<Vec<_>>();
    for session_name in candidates {
        let terminal = Arc::clone(&terminal);
        let (name, directory) = (session_name.clone(), home.clone());
        match tokio::task::spawn_blocking(move || terminal.create(&name, &directory))
            .await
            .map_err(StartScratchTerminalSessionError::Worker)?
        {
            Ok(()) => {
                return Ok(StartedScratchTerminalSession {
                    session_name,
                    observation: None,
                });
            }
            Err(TerminalClientError::AlreadyExists { .. }) => {}
            Err(error) => return Err(StartScratchTerminalSessionError::Terminal(error)),
        }
    }
    Err(StartScratchTerminalSessionError::NamesTaken(base))
}
