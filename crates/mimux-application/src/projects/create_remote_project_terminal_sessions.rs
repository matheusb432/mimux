use mimux_models::{
    ProjectId, RemoteHost, project::session_selection::ProjectTerminalSessionSelection,
};

use super::create_project_terminal_sessions::{
    CreateProjectTerminalSessionsError, ProjectTerminalSessionCreationError,
    validate_and_order_selection,
};
use crate::{
    ports::{RemoteHostClient, TerminalClientError, app_db::AppDb},
    projects::project_store::ProjectReadStore,
};

#[derive(Debug)]
pub struct CreateRemoteProjectTerminalSessions {
    pub project_id: ProjectId,
    pub host: RemoteHost,
    pub session_names: ProjectTerminalSessionSelection,
}

/// Creates the selected sessions of one active project on a configured host, in session index
/// order, through the host's own Mimux, which resolves the project's directory there.
///
/// The selection is checked against this machine's catalog, so the host needs a project with the
/// same ID and session grammar.
#[cqrsy::command]
pub async fn execute(
    command: CreateRemoteProjectTerminalSessions,
    db: &impl AppDb,
    configured_hosts: &[RemoteHost],
    client: &impl RemoteHostClient,
) -> Result<(), CreateProjectTerminalSessionsError> {
    if !configured_hosts.contains(&command.host) {
        return Err(CreateProjectTerminalSessionsError::UnknownHost(
            command.host,
        ));
    }
    let projects = db.projects().list(db).await?;
    if !projects
        .iter()
        .any(|project| project.id() == &command.project_id && project.is_active())
    {
        return Err(CreateProjectTerminalSessionsError::ProjectNotFound {
            project_id: command.project_id,
        });
    }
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
        if let Err(error) = client
            .create_project_session(&command.host, &command.project_id, &session_name)
            .await
        {
            return Err(CreateProjectTerminalSessionsError::Creation {
                project_id: command.project_id,
                session_name,
                created_session_names,
                source: ProjectTerminalSessionCreationError::Terminal(
                    TerminalClientError::Creation(error),
                ),
            });
        }
        created_session_names.push(session_name);
    }
    Ok(())
}
