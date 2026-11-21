use std::{sync::Arc, time::Duration};

use anyhow::Context as _;
use mimux_models::{
    Project, ProjectId, ProjectPath, ScratchSessionBase, SessionName, find_project_session_owner,
    terminal::{
        TerminalCommandLine, TerminalPane, TerminalPaneInput, TerminalPaneLookupError,
        TerminalSessionPanes, find_session_pane,
    },
    terminal_activity::TerminalPaneId,
};
use thiserror::Error;
use tokio::time::Instant;

use crate::{
    ports::{
        FileSystemError, FileSystemProbe, TerminalClient, TerminalClientError, TerminalPaneClient,
        app_db::AppDb,
    },
    projects::project_store::ProjectReadStore as _,
    terminal::{
        NewSessionDirectoryError, SESSION_CREATION_ATTEMPTS_MAX, SessionCreationError,
        create_first_free_session, existing_session_directory, live_session_names,
        scratch_session_directory,
    },
};

/// Bounds the wait for a new session's shell to print something, such as its prompt once its
/// startup files ran, before the command is typed anyway.
const NEW_SHELL_OUTPUT_WAIT_MAX: Duration = Duration::from_secs(3);
const NEW_SHELL_OUTPUT_POLL_INTERVAL: Duration = Duration::from_millis(100);

#[derive(Debug)]
pub struct RunTerminalCommand {
    pub target: RunTerminalCommandTarget,
    pub command: TerminalCommandLine,
    /// Types only into a shell of the POSIX family, for a command line quoted for `sh`.
    pub posix_shell_required: bool,
}

/// The shell a command runs in.
#[derive(Debug)]
pub enum RunTerminalCommandTarget {
    /// `idle_session` when it is one of the active project's sessions and nothing runs in it, as
    /// [`TerminalSessionPanes::sole_idle_shell_pane`] decides, or else a new session of the project
    /// under its first free session name, in `directory` or the project's directory.
    Project {
        project: ProjectId,
        directory: Option<ProjectPath>,
        idle_session: Option<SessionName>,
    },
    /// A new session outside every project under the first free name of `base`, in `directory`
    /// or the home directory.
    Scratch {
        base: ScratchSessionBase,
        directory: Option<ProjectPath>,
    },
    /// The pane an existing session shows, which must run a shell unless `busy_allowed`.
    Session {
        session_name: SessionName,
        busy_allowed: bool,
    },
}

#[derive(Debug, Eq, PartialEq)]
pub struct RunTerminalCommandOk {
    pub session_name: SessionName,
    /// The pane the command was typed into.
    pub pane: TerminalPaneId,
    /// Whether running the command started the session.
    pub created: bool,
}

#[derive(Debug, Error)]
pub enum RunTerminalCommandError {
    #[error("running commands requires a multiplexer lifecycle")]
    UnsupportedLifecycle,
    #[error("no project {0} exists")]
    ProjectNotFound(ProjectId),
    #[error("project {0} is paused")]
    ProjectPaused(ProjectId),
    #[error("project {project} owns the sessions named after {base}")]
    BaseOwned {
        project: ProjectId,
        base: ScratchSessionBase,
    },
    #[error("the directory {0} does not exist")]
    DirectoryNotFound(ProjectPath),
    #[error("reading the directory {directory}")]
    DirectoryUnreadable {
        directory: ProjectPath,
        #[source]
        source: FileSystemError,
    },
    #[error("the server knows no home directory for a new session; name its directory")]
    HomeUnavailable,
    #[error(transparent)]
    SessionNotFound(TerminalPaneLookupError),
    #[error(
        "session {session} runs `{command}` rather than a shell; allow a busy session to type the \
         command into it anyway"
    )]
    Busy {
        session: SessionName,
        command: String,
    },
    #[error("session {session} reads commands with {shell}, which is not a POSIX-family shell")]
    NotPosixShell { session: SessionName, shell: String },
    #[error("new sessions start {shell}, which is not a POSIX-family shell")]
    NewSessionNotPosixShell { shell: String },
    #[error("other sessions took every name tried for the new session")]
    NamesTaken,
    #[error("creating the session")]
    Terminal(#[source] TerminalClientError),
    #[error("terminal worker failed")]
    Worker(#[source] tokio::task::JoinError),
    #[error("listing the terminal panes")]
    Panes(#[source] anyhow::Error),
    #[error("typing the command into session {session}")]
    Typing {
        session: SessionName,
        #[source]
        source: anyhow::Error,
    },
    /// The request left a new session running without typing its command, so retrying it would
    /// start another.
    #[error("session {session} started, but the command was not typed into it")]
    StartedUntyped {
        session: SessionName,
        #[source]
        source: anyhow::Error,
    },
    #[error(transparent)]
    Unexpected(#[from] anyhow::Error),
}

impl From<SessionCreationError> for RunTerminalCommandError {
    fn from(error: SessionCreationError) -> Self {
        match error {
            SessionCreationError::Terminal(error) => Self::Terminal(error),
            SessionCreationError::Worker(error) => Self::Worker(error),
        }
    }
}

impl From<NewSessionDirectoryError> for RunTerminalCommandError {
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

/// Types a command line and Enter into a shell of this machine's multiplexer, reached through
/// `panes`: a new session of a project or outside every project, which it creates the way
/// project and scratch sessions are created and types into once its shell prints something or a
/// bounded wait passes, a session of the project that nothing runs in when the request names one,
/// or an existing session whose shown pane runs a shell unless busy sessions are allowed. A command
/// that requires a POSIX-family shell is typed only into one; a new session that starts another
/// shell is ended again.
#[cqrsy::command]
#[expect(
    clippy::ref_option,
    reason = "cqrsy admits only borrowed dependencies, and the direct-shell lifecycle has no panes"
)]
pub async fn execute(
    command: RunTerminalCommand,
    db: &impl AppDb,
    terminal: Arc<dyn TerminalClient>,
    panes: &Option<impl TerminalPaneClient>,
    file_system: &impl FileSystemProbe,
) -> Result<RunTerminalCommandOk, RunTerminalCommandError> {
    let RunTerminalCommand {
        target,
        command,
        posix_shell_required,
    } = command;
    let panes = panes
        .as_ref()
        .ok_or(RunTerminalCommandError::UnsupportedLifecycle)?;
    let input = TerminalPaneInput::command(command);
    let (directory, candidates) = match target {
        RunTerminalCommandTarget::Session {
            session_name,
            busy_allowed,
        } => {
            return type_into_session(
                panes,
                session_name,
                busy_allowed,
                posix_shell_required,
                &input,
            )
            .await;
        }
        RunTerminalCommandTarget::Project {
            project,
            directory,
            idle_session,
        } => {
            let projects = db.projects().list(db).await?;
            let active_projects = active(&projects);
            let project = projects
                .iter()
                .find(|candidate| *candidate.id() == project)
                .ok_or(RunTerminalCommandError::ProjectNotFound(project))?;
            if !project.is_active() {
                return Err(RunTerminalCommandError::ProjectPaused(project.id().clone()));
            }
            let idle_session = idle_session.filter(|session| {
                find_project_session_owner(&active_projects, session, |project| {
                    project.mux_session_name()
                })
                .is_some_and(|(owner, _)| owner.id() == project.id())
            });
            if let Some(session_name) = idle_session
                && let Some(ran) =
                    type_into_idle_session(panes, session_name, posix_shell_required, &input)
                        .await?
            {
                return Ok(ran);
            }
            let directory = existing_session_directory(
                file_system,
                directory.unwrap_or_else(|| project.path().clone()),
            )?;
            let live = live_session_names(&terminal).await?;
            let candidates = project.mux_session_name().free_session_names(
                &active_projects,
                |project| project.mux_session_name(),
                &live,
                SESSION_CREATION_ATTEMPTS_MAX,
            );
            (directory, candidates)
        }
        RunTerminalCommandTarget::Scratch { base, directory } => {
            let projects = db.projects().list(db).await?;
            let active_projects = active(&projects);
            if let Some((project, _)) =
                find_project_session_owner(&active_projects, base.as_session_name(), |project| {
                    project.mux_session_name()
                })
            {
                return Err(RunTerminalCommandError::BaseOwned {
                    project: project.id().clone(),
                    base,
                });
            }
            let directory = scratch_session_directory(file_system, directory)?;
            let live = live_session_names(&terminal).await?;
            let candidates = base.free_session_names(
                &active_projects,
                |project| project.mux_session_name(),
                &live,
                SESSION_CREATION_ATTEMPTS_MAX,
            );
            (directory, candidates)
        }
    };
    let session_name = create_first_free_session(&terminal, candidates, &directory)
        .await?
        .ok_or(RunTerminalCommandError::NamesTaken)?;
    type_into_new_session(&terminal, panes, session_name, posix_shell_required, &input).await
}

/// Types into the pane `session_name` shows, which must wait at a shell unless `busy_allowed`,
/// and read commands with a POSIX-family shell when `posix_shell_required`.
async fn type_into_session(
    panes: &impl TerminalPaneClient,
    session_name: SessionName,
    busy_allowed: bool,
    posix_shell_required: bool,
    input: &TerminalPaneInput,
) -> Result<RunTerminalCommandOk, RunTerminalCommandError> {
    let sessions = panes
        .list_panes()
        .await
        .map_err(RunTerminalCommandError::Panes)?;
    let pane = find_session_pane(&sessions, &session_name, None)
        .map_err(RunTerminalCommandError::SessionNotFound)?;
    if !busy_allowed && !pane.runs_shell() {
        return Err(RunTerminalCommandError::Busy {
            session: session_name,
            command: pane.foreground_command.clone(),
        });
    }
    if posix_shell_required && !pane.has_posix_shell() {
        return Err(RunTerminalCommandError::NotPosixShell {
            session: session_name,
            shell: shell_label(pane),
        });
    }
    let pane = pane.id;
    match panes.send_input(pane, input).await {
        Ok(()) => Ok(RunTerminalCommandOk {
            session_name,
            pane,
            created: false,
        }),
        Err(source) => Err(RunTerminalCommandError::Typing {
            session: session_name,
            source,
        }),
    }
}

/// Types into `session_name` when nothing runs in it and, when `posix_shell_required`, its shell
/// is of the POSIX family; `None` when it does not run or does not qualify.
async fn type_into_idle_session(
    panes: &impl TerminalPaneClient,
    session_name: SessionName,
    posix_shell_required: bool,
    input: &TerminalPaneInput,
) -> Result<Option<RunTerminalCommandOk>, RunTerminalCommandError> {
    let sessions = panes
        .list_panes()
        .await
        .map_err(RunTerminalCommandError::Panes)?;
    let Some(pane) = sessions
        .iter()
        .find(|session| session.session_name == session_name)
        .and_then(TerminalSessionPanes::sole_idle_shell_pane)
        .filter(|pane| !posix_shell_required || pane.has_posix_shell())
    else {
        return Ok(None);
    };
    let pane = pane.id;
    match panes.send_input(pane, input).await {
        Ok(()) => Ok(Some(RunTerminalCommandOk {
            session_name,
            pane,
            created: false,
        })),
        Err(source) => Err(RunTerminalCommandError::Typing {
            session: session_name,
            source,
        }),
    }
}

/// Types into the session `session_name` that this request created, once its shell starts; a
/// session whose shell is not of the POSIX family that `posix_shell_required` asks for is ended
/// again instead.
async fn type_into_new_session(
    terminal: &Arc<dyn TerminalClient>,
    panes: &impl TerminalPaneClient,
    session_name: SessionName,
    posix_shell_required: bool,
    input: &TerminalPaneInput,
) -> Result<RunTerminalCommandOk, RunTerminalCommandError> {
    let pane = match new_session_pane(panes, &session_name).await {
        Ok(pane) => pane,
        Err(source) => {
            return Err(RunTerminalCommandError::StartedUntyped {
                session: session_name,
                source,
            });
        }
    };
    if posix_shell_required && !pane.has_posix_shell() {
        let shell = shell_label(&pane);
        return Err(match end_session(terminal, &session_name).await {
            Ok(()) => RunTerminalCommandError::NewSessionNotPosixShell { shell },
            Err(source) => RunTerminalCommandError::StartedUntyped {
                session: session_name,
                source: source.context(format!(
                    "its shell {shell} is not a POSIX-family shell, and ending the session failed"
                )),
            },
        });
    }
    match panes.send_input(pane.id, input).await {
        Ok(()) => Ok(RunTerminalCommandOk {
            session_name,
            pane: pane.id,
            created: true,
        }),
        Err(source) => Err(RunTerminalCommandError::StartedUntyped {
            session: session_name,
            source,
        }),
    }
}

async fn end_session(
    terminal: &Arc<dyn TerminalClient>,
    session_name: &SessionName,
) -> anyhow::Result<()> {
    let terminal = Arc::clone(terminal);
    let session_name = session_name.clone();
    tokio::task::spawn_blocking(move || terminal.delete(&session_name))
        .await
        .context("terminal worker failed")?
        .context("ending the session")?;
    Ok(())
}

fn active(projects: &[Project]) -> Vec<&Project> {
    projects
        .iter()
        .filter(|project| project.is_active())
        .collect()
}

/// The pane a new session shows, once it prints something or [`NEW_SHELL_OUTPUT_WAIT_MAX`]
/// passes, since a shell can drop what is typed while its startup files run.
pub(super) async fn new_session_pane(
    panes: &impl TerminalPaneClient,
    session_name: &SessionName,
) -> anyhow::Result<TerminalPane> {
    let deadline = Instant::now() + NEW_SHELL_OUTPUT_WAIT_MAX;
    loop {
        let sessions = panes.list_panes().await?;
        let pane = find_session_pane(&sessions, session_name, None)?.clone();
        let screen = panes
            .capture_pane(pane.id, None)
            .await
            .context("reading the new session's screen")?;
        if Instant::now() >= deadline || screen.lines().any(|line| !line.trim().is_empty()) {
            return Ok(pane);
        }
        tokio::time::sleep(NEW_SHELL_OUTPUT_POLL_INTERVAL).await;
    }
}

/// The shell that would read the command, as refusals name it.
fn shell_label(pane: &TerminalPane) -> String {
    match pane.shell_program() {
        Some(shell) => shell.to_owned(),
        None if pane.foreground_command.is_empty() => "an unknown program".to_owned(),
        None => pane.foreground_command.clone(),
    }
}
