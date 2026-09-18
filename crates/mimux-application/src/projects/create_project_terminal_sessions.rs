use std::{collections::HashSet, sync::Arc};

use mimux_models::{
    ProjectId, ProjectMuxSessionName, ProjectPath, SessionName, TerminalShellLifecycle,
};
use thiserror::Error;

use crate::{
    ports::{
        MuxClient, MuxClientError, TerminalClient, TerminalClientError, TerminalTarget,
        app_db::AppDb,
    },
    projects::project_store::ProjectReadStore,
};

#[derive(Debug)]
pub struct CreateProjectTerminalSessions {
    pub project_id: ProjectId,
    pub session_names: Vec<SessionName>,
}

#[derive(Debug, Error)]
pub enum ProjectTerminalSessionCreationError {
    #[error(transparent)]
    Multiplexer(#[from] MuxClientError),
    #[error(transparent)]
    Terminal(#[from] TerminalClientError),
    #[error("terminal session creation worker stopped")]
    Worker(#[source] tokio::task::JoinError),
}

#[derive(Debug, Error)]
pub enum CreateProjectTerminalSessionsError {
    #[error("at least one terminal session must be selected")]
    EmptySelection,
    #[error("terminal session is selected more than once: {session_name}")]
    DuplicateSelection { session_name: SessionName },
    #[error("project not found: {project_id}")]
    ProjectNotFound { project_id: ProjectId },
    #[error("terminal session does not belong to project: {project_id}/{session_name}")]
    InvalidSessionSelection {
        project_id: ProjectId,
        session_name: SessionName,
    },
    #[error(transparent)]
    Unexpected(#[from] anyhow::Error),
    #[error("creating project terminal session {session_name}")]
    Creation {
        project_id: ProjectId,
        session_name: SessionName,
        created_session_names: Vec<SessionName>,
        #[source]
        source: ProjectTerminalSessionCreationError,
    },
}

/// Creates the selected sessions for one enabled project in configured slot order.
///
/// All database-backed validation completes against one read snapshot before the first
/// terminal mutation. If a later creation fails, the error reports every session already created
/// by this command because terminal process mutations cannot be rolled back.
#[cqrsy::command]
pub async fn execute(
    command: CreateProjectTerminalSessions,
    lifecycle: &TerminalShellLifecycle,
    db: &impl AppDb,
    multiplexer: &impl MuxClient,
    terminal: Arc<dyn TerminalClient>,
) -> Result<(), CreateProjectTerminalSessionsError> {
    validate_selection_shape(&command.session_names)?;

    let projects = db.projects().list(db).await?;
    let project = projects
        .iter()
        .find(|project| project.id() == &command.project_id && project.is_enabled())
        .ok_or_else(|| CreateProjectTerminalSessionsError::ProjectNotFound {
            project_id: command.project_id.clone(),
        })?;
    let directory = project.path().clone();
    let mux_session_name = project.mux_session_name().clone();
    let other_session_names = projects
        .iter()
        .filter(|project| project.id() != &command.project_id && project.is_enabled())
        .map(|project| SessionName::from(project.mux_session_name().clone()))
        .collect::<Vec<_>>();
    let session_names = validate_and_order_selection(
        &command.project_id,
        &mux_session_name,
        &other_session_names,
        &command.session_names,
    )?;

    match *lifecycle {
        TerminalShellLifecycle::Tmux => {
            create_mux_sessions(multiplexer, command.project_id, &directory, session_names).await
        }
        TerminalShellLifecycle::Shell => {
            create_shell_sessions(terminal, command.project_id, directory, session_names).await
        }
    }
}

fn validate_selection_shape(
    session_names: &[SessionName],
) -> Result<(), CreateProjectTerminalSessionsError> {
    if session_names.is_empty() {
        return Err(CreateProjectTerminalSessionsError::EmptySelection);
    }
    let mut unique = HashSet::with_capacity(session_names.len());
    if let Some(session_name) = session_names
        .iter()
        .find(|session_name| !unique.insert((*session_name).clone()))
    {
        return Err(CreateProjectTerminalSessionsError::DuplicateSelection {
            session_name: session_name.clone(),
        });
    }
    Ok(())
}

fn validate_and_order_selection(
    project_id: &ProjectId,
    canonical_session_name: &ProjectMuxSessionName,
    other_canonical_session_names: &[SessionName],
    selected_session_names: &[SessionName],
) -> Result<Vec<SessionName>, CreateProjectTerminalSessionsError> {
    let allowed_session_names = canonical_session_name.allowed_session_names();
    if let Some(session_name) = selected_session_names.iter().find(|session_name| {
        !allowed_session_names.contains(session_name)
            || other_canonical_session_names.contains(session_name)
    }) {
        return Err(
            CreateProjectTerminalSessionsError::InvalidSessionSelection {
                project_id: project_id.clone(),
                session_name: session_name.clone(),
            },
        );
    }

    Ok(allowed_session_names
        .into_iter()
        .filter(|session_name| selected_session_names.contains(session_name))
        .collect())
}

async fn create_mux_sessions(
    multiplexer: &impl MuxClient,
    project_id: ProjectId,
    directory: &ProjectPath,
    session_names: Vec<SessionName>,
) -> Result<(), CreateProjectTerminalSessionsError> {
    let mut created_session_names = Vec::with_capacity(session_names.len());
    for session_name in session_names {
        if let Err(source) = multiplexer.create_session(&session_name, directory).await {
            return Err(CreateProjectTerminalSessionsError::Creation {
                project_id,
                session_name,
                created_session_names,
                source: source.into(),
            });
        }
        created_session_names.push(session_name);
    }
    Ok(())
}

async fn create_shell_sessions(
    terminal: Arc<dyn TerminalClient>,
    project_id: ProjectId,
    directory: ProjectPath,
    session_names: Vec<SessionName>,
) -> Result<(), CreateProjectTerminalSessionsError> {
    let mut created_session_names = Vec::with_capacity(session_names.len());
    for session_name in session_names {
        let target = TerminalTarget::ProjectShell {
            session_name: session_name.clone(),
            directory: directory.clone(),
        };
        let terminal = Arc::clone(&terminal);
        let result = tokio::task::spawn_blocking(move || terminal.create(&target)).await;
        let result = result.map_err(ProjectTerminalSessionCreationError::Worker);
        if let Err(source) =
            result.and_then(|result| result.map_err(ProjectTerminalSessionCreationError::Terminal))
        {
            return Err(CreateProjectTerminalSessionsError::Creation {
                project_id,
                session_name,
                created_session_names,
                source,
            });
        }
        created_session_names.push(session_name);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::{collections::VecDeque, sync::Mutex};

    use super::*;

    struct FailingMuxClient {
        results: Mutex<VecDeque<Result<(), MuxClientError>>>,
    }

    impl MuxClient for FailingMuxClient {
        fn session_names(&self) -> impl Future<Output = Result<Vec<SessionName>, MuxClientError>> {
            std::future::ready(Ok(Vec::new()))
        }

        fn create_session(
            &self,
            _session_name: &SessionName,
            _directory: &ProjectPath,
        ) -> impl Future<Output = Result<(), MuxClientError>> {
            let result = self.results.lock().unwrap().pop_front().unwrap();
            std::future::ready(result)
        }
    }

    fn session_name(value: &str) -> SessionName {
        SessionName::try_new(value).unwrap()
    }

    #[tokio::test]
    async fn reports_sessions_created_before_a_batch_failure() {
        let multiplexer = FailingMuxClient {
            results: Mutex::new(VecDeque::from([
                Ok(()),
                Err(MuxClientError::Creation {
                    message: "injected failure".to_owned(),
                }),
            ])),
        };
        let error = create_mux_sessions(
            &multiplexer,
            ProjectId::try_new("MUX").unwrap(),
            &ProjectPath::try_new("/projects/mux").unwrap(),
            vec![session_name("mux-1"), session_name("mux-2")],
        )
        .await
        .unwrap_err();

        assert!(matches!(
            error,
            CreateProjectTerminalSessionsError::Creation {
                session_name: failed_session_name,
                created_session_names,
                ..
            } if failed_session_name == session_name("mux-2")
                && created_session_names == [session_name("mux-1")]
        ));
    }
}
