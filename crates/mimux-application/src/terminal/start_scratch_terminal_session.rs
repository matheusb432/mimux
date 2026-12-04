use std::sync::Arc;

use mimux_models::{
    ProjectId, ProjectPath, RemoteHost, RemoteHostListing, RemoteHostSessions,
    RemoteHostUnavailable, ScratchSessionBase, SessionName, TerminalShellLifecycle,
    find_project_session_owner,
};
use thiserror::Error;

use crate::{
    ports::{
        FileSystemError, FileSystemProbe, RemoteHostClient, RemoteScratchSessionError,
        TerminalClient, TerminalClientError, app_db::AppDb,
    },
    projects::project_store::ProjectReadStore as _,
    terminal::{
        NewSessionDirectoryError, SESSION_CREATION_ATTEMPTS_MAX, SessionCreationError,
        create_first_free_session, live_session_names,
        remote_host_admission::{self, RemoteHostAdmissionError},
        scratch_session_directory,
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
    /// A configured host, in `directory` there or else the home directory there.
    Remote {
        host: RemoteHost,
        directory: Option<ProjectPath>,
    },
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
    #[error("{} is not answering", .0.host())]
    HostUnavailable(Box<RemoteHostUnavailable>),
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
    #[error(transparent)]
    Remote(RemoteScratchSessionError),
    #[error(transparent)]
    Unexpected(#[from] anyhow::Error),
}

/// Starts a session outside every project, on this machine or through a configured host's own
/// Mimux, in the directory the command names there or else the home directory there, under the
/// first name of `base` that no running session or active project holds. A host the latest of
/// `remote_hosts` holds as not answering is refused without contacting it. Saved tabs are
/// unaffected.
#[cqrsy::command]
pub async fn execute(
    command: StartScratchTerminalSession,
    db: &impl AppDb,
    lifecycle: &TerminalShellLifecycle,
    terminal: Arc<dyn TerminalClient>,
    file_system: &impl FileSystemProbe,
    remote_hosts: &[RemoteHostSessions],
    remote: &impl RemoteHostClient,
) -> Result<StartedScratchTerminalSession, StartScratchTerminalSessionError> {
    let StartScratchTerminalSession { base, machine } = command;
    let directory = match machine {
        ScratchSessionMachine::Local { directory } => directory,
        ScratchSessionMachine::Remote { host, directory } => {
            return start_remote(base, host, directory, remote_hosts, remote).await;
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

/// Starts the session through the host's own Mimux, which checks `directory` there, and reads the
/// host's listing that shows it.
async fn start_remote(
    base: ScratchSessionBase,
    host: RemoteHost,
    directory: Option<ProjectPath>,
    remote_hosts: &[RemoteHostSessions],
    remote: &impl RemoteHostClient,
) -> Result<StartedScratchTerminalSession, StartScratchTerminalSessionError> {
    remote_host_admission::admit(&host, remote_hosts)?;
    let session_name = remote
        .start_scratch_session(&host, &base, directory.as_ref())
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
            wake: mimux_models::RemoteHostWake::default(),
            wakeable_hosts: Vec::new(),
        });
    Ok(StartedScratchTerminalSession {
        session_name,
        observation,
    })
}

impl From<RemoteHostAdmissionError> for StartScratchTerminalSessionError {
    fn from(error: RemoteHostAdmissionError) -> Self {
        match error {
            RemoteHostAdmissionError::UnknownHost(host) => Self::UnknownHost(host),
            RemoteHostAdmissionError::HostUnavailable(unavailable) => {
                Self::HostUnavailable(unavailable)
            }
        }
    }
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

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use mimux_models::{UploadFileBytes, UploadFileName, files::AbsoluteFilePath};

    use super::*;
    use crate::ports::{RemoteHostCommandError, RemoteProjectUploadError};

    /// A host whose Mimux answers each start with `answer` and records the directory it was asked
    /// for.
    #[derive(Clone)]
    struct Host {
        answer: fn() -> Result<SessionName, RemoteScratchSessionError>,
        directories: Arc<Mutex<Vec<Option<ProjectPath>>>>,
    }

    impl Host {
        fn new(answer: fn() -> Result<SessionName, RemoteScratchSessionError>) -> Self {
            Self {
                answer,
                directories: Arc::default(),
            }
        }
    }

    impl RemoteHostClient for Host {
        fn list_sessions(
            &self,
            _: &RemoteHost,
        ) -> impl Future<Output = anyhow::Result<Vec<SessionName>>> + Send {
            std::future::ready(Ok(vec![session("quake-2")]))
        }

        fn create_project_session(
            &self,
            _: &RemoteHost,
            _: &ProjectId,
            _: &SessionName,
        ) -> impl Future<Output = Result<(), RemoteHostCommandError>> + Send {
            std::future::ready(Err(RemoteHostCommandError::Failed(anyhow::anyhow!(
                "scratch starts create no project session"
            ))))
        }

        fn start_scratch_session(
            &self,
            _: &RemoteHost,
            _: &ScratchSessionBase,
            directory: Option<&ProjectPath>,
        ) -> impl Future<Output = Result<SessionName, RemoteScratchSessionError>> + Send {
            self.directories.lock().unwrap().push(directory.cloned());
            std::future::ready((self.answer)())
        }

        fn delete_session(
            &self,
            _: &RemoteHost,
            _: &SessionName,
        ) -> impl Future<Output = Result<bool, RemoteHostCommandError>> + Send {
            std::future::ready(Err(RemoteHostCommandError::Failed(anyhow::anyhow!(
                "scratch starts delete no session"
            ))))
        }

        fn upload_project_file(
            &self,
            _: &RemoteHost,
            _: &ProjectId,
            _: &UploadFileName,
            _: &UploadFileBytes,
        ) -> impl Future<Output = Result<AbsoluteFilePath, RemoteProjectUploadError>> + Send
        {
            std::future::ready(Err(RemoteProjectUploadError::Failed(anyhow::anyhow!(
                "scratch starts upload no file"
            ))))
        }
    }

    fn session(name: &str) -> SessionName {
        SessionName::try_new(name.to_owned()).unwrap()
    }

    fn base() -> ScratchSessionBase {
        ScratchSessionBase::try_new(session("quake")).unwrap()
    }

    fn notebook() -> RemoteHost {
        RemoteHost::try_new("notebook".to_owned()).unwrap()
    }

    /// `notebook` as the latest listing holds it.
    fn listed(listing: RemoteHostListing) -> [RemoteHostSessions; 1] {
        [RemoteHostSessions {
            connection: mimux_models::RemoteHostConnection::default(),
            host: notebook(),
            listing,
            wake: mimux_models::RemoteHostWake::default(),
            wakeable_hosts: Vec::new(),
        }]
    }

    fn answering() -> [RemoteHostSessions; 1] {
        listed(RemoteHostListing::Running(Vec::new()))
    }

    fn work_directory() -> ProjectPath {
        ProjectPath::try_new("/srv/work".into()).unwrap()
    }

    #[tokio::test]
    async fn a_host_starts_the_session_in_the_directory_named_there_and_publishes_its_listing() {
        let host = Host::new(|| Ok(session("quake-2")));
        let started = start_remote(
            base(),
            notebook(),
            Some(work_directory()),
            &answering(),
            &host,
        )
        .await
        .unwrap();
        assert_eq!(started.session_name, session("quake-2"));
        assert!(started.observation.is_some());
        let unpublished = start_remote(
            base(),
            notebook(),
            None,
            &answering(),
            &Host::new(|| Ok(session("quake-3"))),
        )
        .await
        .unwrap();
        assert!(unpublished.observation.is_none());
        assert_eq!(*host.directories.lock().unwrap(), [Some(work_directory())]);
    }

    #[tokio::test]
    async fn a_host_that_refuses_the_directory_starts_nothing_elsewhere() {
        let host = Host::new(|| {
            Err(RemoteScratchSessionError::Unsupported(
                "the Mimux on notebook predates starting sessions in a directory".to_owned(),
            ))
        });
        let error = start_remote(
            base(),
            notebook(),
            Some(work_directory()),
            &answering(),
            &host,
        )
        .await
        .unwrap_err();
        assert!(matches!(
            error,
            StartScratchTerminalSessionError::Remote(RemoteScratchSessionError::Unsupported(_))
        ));
        assert_eq!(*host.directories.lock().unwrap(), [Some(work_directory())]);
    }

    #[tokio::test]
    async fn an_unconfigured_host_or_one_held_as_not_answering_is_refused_without_contacting_it() {
        let host = Host::new(|| Ok(session("quake")));
        let error = start_remote(base(), notebook(), Some(work_directory()), &[], &host)
            .await
            .unwrap_err();
        assert!(matches!(
            error,
            StartScratchTerminalSessionError::UnknownHost(_)
        ));
        let asleep = listed(RemoteHostListing::Unreachable {
            cause: mimux_models::RemoteHostUnavailableCause::AsleepOrOff,
            reason: "Tailscale holds notebook as offline".to_owned(),
            last_known_sessions: Vec::new(),
        });
        let error = start_remote(base(), notebook(), None, &asleep, &host)
            .await
            .unwrap_err();
        assert!(
            matches!(
                &error,
                StartScratchTerminalSessionError::HostUnavailable(unavailable)
                    if unavailable.host() == &notebook()
            ),
            "{error:?}"
        );
        assert!(host.directories.lock().unwrap().is_empty());
    }
}
