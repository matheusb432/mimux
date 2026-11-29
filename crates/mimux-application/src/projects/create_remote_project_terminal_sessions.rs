use mimux_models::{
    ProjectId, RemoteHost, RemoteHostSessions,
    project::session_selection::ProjectTerminalSessionSelection,
};

use super::create_project_terminal_sessions::{
    CreateProjectTerminalSessionsError, ProjectTerminalSessionCreationError,
    validate_and_order_selection,
};
use crate::{
    ports::{RemoteHostClient, RemoteHostCommandError, TerminalClientError, app_db::AppDb},
    projects::project_store::ProjectReadStore,
    terminal::remote_host_admission::{self, RemoteHostAdmissionError},
};

#[derive(Debug)]
pub struct CreateRemoteProjectTerminalSessions {
    pub project_id: ProjectId,
    pub host: RemoteHost,
    pub session_names: ProjectTerminalSessionSelection,
}

impl From<RemoteHostAdmissionError> for CreateProjectTerminalSessionsError {
    fn from(error: RemoteHostAdmissionError) -> Self {
        match error {
            RemoteHostAdmissionError::UnknownHost(host) => Self::UnknownHost(host),
            RemoteHostAdmissionError::HostUnavailable(unavailable) => {
                Self::HostUnavailable(unavailable)
            }
        }
    }
}

/// Creates the selected sessions of one active project on a configured host, in session index
/// order, through the host's own Mimux, which resolves the project's directory there. A host the
/// latest listing holds as not answering is refused before any connection, and one `ssh` does
/// not reach fails its creation as [`TerminalClientError::HostUnreachable`].
///
/// The selection is checked against this machine's catalog, so the host needs a project with the
/// same ID and session grammar; a host without the project's checkout refuses as
/// [`CreateProjectTerminalSessionsError::CheckoutMissing`].
#[cqrsy::command]
pub async fn execute(
    command: CreateRemoteProjectTerminalSessions,
    db: &impl AppDb,
    remote_hosts: &[RemoteHostSessions],
    client: &impl RemoteHostClient,
) -> Result<(), CreateProjectTerminalSessionsError> {
    remote_host_admission::admit(&command.host, remote_hosts)?;
    let projects = db.projects().list(db).await?;
    let Some(directory) = projects
        .iter()
        .find(|project| project.id() == &command.project_id && project.is_active())
        .map(|project| project.path().clone())
    else {
        return Err(CreateProjectTerminalSessionsError::ProjectNotFound {
            project_id: command.project_id,
        });
    };
    let active_projects = projects
        .iter()
        .filter(|project| project.is_active())
        .collect::<Vec<_>>();
    let session_names = validate_and_order_selection(
        &command.project_id,
        &active_projects,
        command.session_names.as_slice(),
    )?;
    let mut created_session_names = Vec::with_capacity(session_names.len());
    for session_name in session_names {
        match client
            .create_project_session(&command.host, &command.project_id, &session_name)
            .await
        {
            Ok(()) => {}
            Err(RemoteHostCommandError::CheckoutMissing(_)) if created_session_names.is_empty() => {
                return Err(CreateProjectTerminalSessionsError::CheckoutMissing {
                    project_id: command.project_id,
                    directory,
                    host: Some(command.host),
                });
            }
            Err(error) => {
                return Err(CreateProjectTerminalSessionsError::Creation {
                    project_id: command.project_id,
                    session_name,
                    created_session_names,
                    source: ProjectTerminalSessionCreationError::Terminal(creation_failure(error)),
                });
            }
        }
        created_session_names.push(session_name);
    }
    Ok(())
}

fn creation_failure(error: RemoteHostCommandError) -> TerminalClientError {
    match error {
        RemoteHostCommandError::Unreachable(unreachable) => TerminalClientError::HostUnreachable {
            failure: unreachable.failure,
            error: anyhow::Error::new(unreachable),
        },
        RemoteHostCommandError::Failed(error) => TerminalClientError::Creation(error),
        refused @ RemoteHostCommandError::CheckoutMissing(_) => {
            TerminalClientError::Creation(anyhow::Error::new(refused))
        }
    }
}
