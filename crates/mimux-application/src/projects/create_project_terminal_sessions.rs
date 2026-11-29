use std::sync::Arc;

use mimux_models::{
    Project, ProjectId, ProjectPath, RemoteHost, SessionName, find_project_session_owner,
    project::session_selection::ProjectTerminalSessionSelection,
};
use thiserror::Error;

use crate::{
    ports::{FileSystemError, FileSystemProbe, TerminalClient, TerminalClientError, app_db::AppDb},
    projects::project_store::ProjectReadStore,
    terminal::{DirectoryPresenceError, present_directory},
};

#[derive(Debug)]
pub struct CreateProjectTerminalSessions {
    pub project_id: ProjectId,
    pub session_names: ProjectTerminalSessionSelection,
}

#[derive(Debug, Error)]
pub enum ProjectTerminalSessionCreationError {
    #[error(transparent)]
    Terminal(#[from] TerminalClientError),
    #[error("terminal session creation worker stopped")]
    Worker(#[source] tokio::task::JoinError),
}

#[derive(Debug, Error)]
pub enum CreateProjectTerminalSessionsError {
    #[error("project not found: {project_id}")]
    ProjectNotFound { project_id: ProjectId },
    #[error("terminal session does not belong to project: {project_id}/{session_name}")]
    InvalidSessionSelection {
        project_id: ProjectId,
        session_name: SessionName,
    },
    #[error("{0} is not a configured remote host")]
    UnknownHost(mimux_models::RemoteHost),
    #[error("{} is not answering", .0.host())]
    HostUnavailable(Box<mimux_models::RemoteHostUnavailable>),
    /// The machine that would start the sessions has no checkout of the project at its catalog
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

/// Creates the selected sessions for one active project in session index order, in the project's
/// directory, which must exist on this machine.
///
/// All database-backed validation completes against one read snapshot, and the directory is
/// checked, before the first terminal mutation. If a later creation fails, the error reports every
/// session already created by this command because terminal process mutations cannot be rolled
/// back.
#[cqrsy::command]
pub async fn execute(
    command: CreateProjectTerminalSessions,
    db: &impl AppDb,
    file_system: &impl FileSystemProbe,
    terminal: Arc<dyn TerminalClient>,
) -> Result<(), CreateProjectTerminalSessionsError> {
    let projects = db.projects().list(db).await?;
    let project = projects
        .iter()
        .find(|project| project.id() == &command.project_id && project.is_active())
        .ok_or_else(|| CreateProjectTerminalSessionsError::ProjectNotFound {
            project_id: command.project_id.clone(),
        })?;
    let directory = project.path().clone();
    let active_projects = projects
        .iter()
        .filter(|project| project.is_active())
        .collect::<Vec<_>>();
    let session_names = validate_and_order_selection(
        &command.project_id,
        &active_projects,
        command.session_names.as_slice(),
    )?;
    let directory = project_checkout(file_system, &command.project_id, directory)?;
    create_sessions(terminal, command.project_id, directory, session_names).await
}

/// The project's catalog `directory` when this machine has it as a directory.
fn project_checkout(
    file_system: &impl FileSystemProbe,
    project_id: &ProjectId,
    directory: ProjectPath,
) -> Result<ProjectPath, CreateProjectTerminalSessionsError> {
    present_directory(file_system, directory).map_err(|error| match error {
        DirectoryPresenceError::Missing(directory) => {
            CreateProjectTerminalSessionsError::CheckoutMissing {
                project_id: project_id.clone(),
                directory,
                host: None,
            }
        }
        DirectoryPresenceError::Unreadable { directory, source } => {
            CreateProjectTerminalSessionsError::CheckoutUnreadable {
                project_id: project_id.clone(),
                directory,
                source,
            }
        }
    })
}

pub(super) fn validate_and_order_selection(
    project_id: &ProjectId,
    active_projects: &[&Project],
    selected_session_names: &[SessionName],
) -> Result<Vec<SessionName>, CreateProjectTerminalSessionsError> {
    let mut ordered = Vec::with_capacity(selected_session_names.len());
    for session_name in selected_session_names {
        let Some(index) = find_project_session_owner(active_projects, session_name, |project| {
            project.mux_session_name()
        })
        .filter(|(owner, _)| owner.id() == project_id)
        .map(|(_, index)| index) else {
            return Err(
                CreateProjectTerminalSessionsError::InvalidSessionSelection {
                    project_id: project_id.clone(),
                    session_name: session_name.clone(),
                },
            );
        };
        ordered.push((index, session_name.clone()));
    }
    ordered.sort_by_key(|(index, _)| *index);
    Ok(ordered
        .into_iter()
        .map(|(_, session_name)| session_name)
        .collect())
}

async fn create_sessions(
    terminal: Arc<dyn TerminalClient>,
    project_id: ProjectId,
    directory: ProjectPath,
    session_names: Vec<SessionName>,
) -> Result<(), CreateProjectTerminalSessionsError> {
    let mut created_session_names = Vec::with_capacity(session_names.len());
    for session_name in session_names {
        let terminal = Arc::clone(&terminal);
        let (worker_session_name, worker_directory) = (session_name.clone(), directory.clone());
        let result = tokio::task::spawn_blocking(move || {
            terminal.create(&worker_session_name, &worker_directory)
        })
        .await;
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

    use mimux_models::terminal::dimensions::TerminalDimensions;

    use super::*;
    use crate::ports::{TerminalSession, TerminalTarget};

    struct FailingTerminalClient {
        results: Mutex<VecDeque<Result<(), TerminalClientError>>>,
    }

    impl TerminalClient for FailingTerminalClient {
        fn session_names(&self) -> Result<Vec<SessionName>, TerminalClientError> {
            Ok(Vec::new())
        }

        fn target_exists(&self, _target: &TerminalTarget) -> Result<bool, TerminalClientError> {
            Ok(false)
        }

        fn open(
            &self,
            _target: &TerminalTarget,
            _dimensions: TerminalDimensions,
            _visibility: mimux_models::terminal::TerminalVisibility,
        ) -> Result<Box<dyn TerminalSession>, TerminalClientError> {
            Err(TerminalClientError::Open(anyhow::anyhow!(
                "creation tests open no terminals"
            )))
        }

        fn create(
            &self,
            _session_name: &SessionName,
            _directory: &ProjectPath,
        ) -> Result<(), TerminalClientError> {
            self.results.lock().unwrap().pop_front().unwrap()
        }

        fn delete(&self, _session_name: &SessionName) -> Result<bool, TerminalClientError> {
            Ok(false)
        }
    }

    fn session_name(value: &str) -> SessionName {
        SessionName::try_new(value.to_owned()).unwrap()
    }

    fn project(id: &str, canonical: &str) -> Project {
        Project::new(
            ProjectId::try_new(id.to_owned()).unwrap(),
            mimux_models::ProjectName::try_new(id.to_owned()).unwrap(),
            mimux_models::ProjectMuxSessionName::try_new(canonical.to_owned()).unwrap(),
            ProjectPath::try_new(format!("/projects/{id}").into()).unwrap(),
            None,
            mimux_models::ProjectStatus::Active,
        )
    }

    #[test]
    fn selection_accepts_any_owned_index_in_index_order_and_rejects_claimed_names() {
        let projects = [project("MUX", "mux"), project("MXO", "mux-1")];
        let active_projects = projects.iter().collect::<Vec<_>>();
        let project_id = ProjectId::try_new("MUX".to_owned()).unwrap();

        let ordered = validate_and_order_selection(
            &project_id,
            &active_projects,
            &[
                session_name("mux-12"),
                session_name("mux"),
                session_name("mux-3"),
            ],
        )
        .unwrap();
        assert_eq!(
            ordered,
            [
                session_name("mux"),
                session_name("mux-3"),
                session_name("mux-12")
            ]
        );

        for rejected in ["mux-1", "mux-01", "other"] {
            assert!(matches!(
                validate_and_order_selection(
                    &project_id,
                    &active_projects,
                    &[session_name(rejected)],
                ),
                Err(CreateProjectTerminalSessionsError::InvalidSessionSelection { .. })
            ));
        }
    }

    #[tokio::test]
    async fn reports_sessions_created_before_a_batch_failure() {
        let terminal = Arc::new(FailingTerminalClient {
            results: Mutex::new(VecDeque::from([
                Ok(()),
                Err(TerminalClientError::Creation(anyhow::anyhow!(
                    "injected failure"
                ))),
            ])),
        });
        let error = create_sessions(
            terminal,
            ProjectId::try_new("MUX".to_owned()).unwrap(),
            ProjectPath::try_new("/projects/mux".into()).unwrap(),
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
