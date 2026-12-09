use std::sync::Arc;

use mimux_models::{
    Project, ProjectPath, SessionName, TerminalMultiplexer, TerminalShellLifecycle,
    find_project_session_owner,
    terminal::{
        SessionCompanion, TerminalCommandLine, TerminalCommandLineError, TerminalPane,
        TerminalPaneInput, TerminalPaneLookupError, TerminalToolLaunch, find_session_pane,
    },
    terminal_activity::{TerminalPaneId, TerminalTool},
};
use thiserror::Error;

use crate::{
    ports::{
        FileSystemError, FileSystemProbe, GitProjects, TerminalClient, TerminalClientError,
        TerminalPaneClient, app_db::AppDb,
    },
    projects::project_store::ProjectReadStore as _,
    terminal::{
        NewSessionDirectoryError, SessionCreationError, create_first_free_session,
        existing_session_directory, run_terminal_command::new_session_pane,
    },
};

#[derive(Debug)]
pub struct EnsureTerminalToolSession {
    pub session: SessionName,
    pub tool: TerminalTool,
    /// The lifecycle that keeps this machine's sessions; only herdr-core's attachments show
    /// companions.
    pub lifecycle: TerminalShellLifecycle,
}

#[derive(Debug, Eq, PartialEq)]
pub struct EnsureTerminalToolSessionOk {
    /// The companion's session name.
    pub session_name: SessionName,
    /// Whether the request started the companion.
    pub created: bool,
    pub start: TerminalToolStart,
}

/// What the request found in front of the tool's companion, and so whether it started the tool.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TerminalToolStart {
    /// The tool was already in front.
    Running,
    /// The companion waited at its shell, or had just started, and the tool's command was typed
    /// there.
    Started,
    /// Another program was in front, so nothing was typed.
    OtherProgramInFront,
}

#[derive(Debug, Error)]
pub enum EnsureTerminalToolSessionError {
    #[error("tool companions require herdr-core, whose attachments show a session's companions")]
    UnsupportedLifecycle,
    #[error("no active project owns the session {0}")]
    SessionOutsideProjects(SessionName),
    #[error("the session {0} is itself a companion of another session")]
    SessionIsCompanion(SessionName),
    #[error("the directory {0} does not exist")]
    DirectoryNotFound(ProjectPath),
    #[error("reading the directory {directory}")]
    DirectoryUnreadable {
        directory: ProjectPath,
        #[source]
        source: FileSystemError,
    },
    #[error("the directory {directory} does not fit in the command that starts gtl there")]
    UntypableDirectory {
        directory: ProjectPath,
        #[source]
        source: TerminalCommandLineError,
    },
    #[error("reading whether gtl manages project {project}")]
    GitProjects {
        project: mimux_models::ProjectId,
        #[source]
        source: anyhow::Error,
    },
    #[error("creating the session")]
    Terminal(#[source] TerminalClientError),
    #[error("terminal worker failed")]
    Worker(#[source] tokio::task::JoinError),
    #[error("listing the terminal panes")]
    Panes(#[source] anyhow::Error),
    #[error("typing the tool's command into session {session}")]
    Typing {
        session: SessionName,
        #[source]
        source: anyhow::Error,
    },
    /// The request left a new companion running without typing its command; retrying it types
    /// the command into that companion.
    #[error("session {session} started, but the tool's command was not typed into it")]
    StartedUntyped {
        session: SessionName,
        #[source]
        source: anyhow::Error,
    },
    #[error(transparent)]
    Unexpected(#[from] anyhow::Error),
}

impl From<SessionCreationError> for EnsureTerminalToolSessionError {
    fn from(error: SessionCreationError) -> Self {
        match error {
            SessionCreationError::Terminal(error) => Self::Terminal(error),
            SessionCreationError::Worker(error) => Self::Worker(error),
        }
    }
}

/// Finds or starts the session's companion for its tool on this machine, and types the tool's
/// command into it unless the tool or another program is already in front. A new companion
/// starts in the directory of the active project that owns the session.
#[cqrsy::command]
#[expect(
    clippy::ref_option,
    reason = "cqrsy admits only borrowed dependencies, and the direct-shell lifecycle has no panes"
)]
pub async fn execute(
    command: EnsureTerminalToolSession,
    db: &impl AppDb,
    terminal: Arc<dyn TerminalClient>,
    panes: &Option<impl TerminalPaneClient>,
    file_system: &impl FileSystemProbe,
    git_projects: &impl GitProjects,
) -> Result<EnsureTerminalToolSessionOk, EnsureTerminalToolSessionError> {
    let EnsureTerminalToolSession {
        session,
        tool,
        lifecycle,
    } = command;
    let (TerminalShellLifecycle::Multiplexer(TerminalMultiplexer::HerdrCore), Some(panes)) =
        (lifecycle, panes.as_ref())
    else {
        return Err(EnsureTerminalToolSessionError::UnsupportedLifecycle);
    };
    let session_name = SessionCompanion::Tool(tool)
        .name_for(&session)
        .ok_or_else(|| EnsureTerminalToolSessionError::SessionIsCompanion(session.clone()))?;
    let projects = db.projects().list(db).await?;
    let active_projects: Vec<&Project> = projects
        .iter()
        .filter(|project| project.is_active())
        .collect();
    let project = find_project_session_owner(&active_projects, &session, |project| {
        project.mux_session_name()
    })
    .map(|(project, _)| *project)
    .ok_or(EnsureTerminalToolSessionError::SessionOutsideProjects(
        session,
    ))?;
    if let Some(shown) = shown_pane(panes, &session_name).await? {
        return start_in_shown_pane(panes, git_projects, project, tool, session_name, &shown).await;
    }
    let directory = existing_session_directory(file_system, project.path().clone()).map_err(
        |error| match error {
            NewSessionDirectoryError::NotFound(directory) => {
                EnsureTerminalToolSessionError::DirectoryNotFound(directory)
            }
            NewSessionDirectoryError::Unreadable { directory, source } => {
                EnsureTerminalToolSessionError::DirectoryUnreadable { directory, source }
            }
            NewSessionDirectoryError::HomeUnavailable => {
                EnsureTerminalToolSessionError::Unexpected(anyhow::anyhow!(
                    "a project directory needs no home directory"
                ))
            }
        },
    )?;
    let command_line = tool_command_line(git_projects, project, tool).await?;
    if create_first_free_session(&terminal, vec![session_name.clone()], &directory)
        .await?
        .is_none()
    {
        // A concurrent request started the companion first.
        let shown = shown_pane(panes, &session_name).await?.ok_or_else(|| {
            EnsureTerminalToolSessionError::Panes(anyhow::anyhow!(
                "session {session_name} started elsewhere but shows no pane"
            ))
        })?;
        return start_in_shown_pane(panes, git_projects, project, tool, session_name, &shown).await;
    }
    let typed = async {
        let pane = new_session_pane(panes, &session_name).await?;
        panes
            .send_input(pane.id, &TerminalPaneInput::command(command_line))
            .await
    }
    .await;
    match typed {
        Ok(()) => Ok(EnsureTerminalToolSessionOk {
            session_name,
            created: true,
            start: TerminalToolStart::Started,
        }),
        Err(source) => Err(EnsureTerminalToolSessionError::StartedUntyped {
            session: session_name,
            source,
        }),
    }
}

/// The pane `session_name` shows, or `None` when the session does not run.
async fn shown_pane(
    panes: &impl TerminalPaneClient,
    session_name: &SessionName,
) -> Result<Option<TerminalPane>, EnsureTerminalToolSessionError> {
    let sessions = panes
        .list_panes()
        .await
        .map_err(EnsureTerminalToolSessionError::Panes)?;
    match find_session_pane(&sessions, session_name, None) {
        Ok(pane) => Ok(Some(pane.clone())),
        Err(TerminalPaneLookupError::SessionNotFound(_)) => Ok(None),
        Err(error) => Err(EnsureTerminalToolSessionError::Panes(error.into())),
    }
}

/// What the companion's shown pane holds in front.
enum ShownPane {
    Tool,
    Shell(TerminalPaneId),
    OtherProgram,
}

impl ShownPane {
    fn from_pane(pane: &TerminalPane, tool: TerminalTool) -> Self {
        if TerminalTool::from_process_name(&pane.foreground_command) == Some(tool) {
            Self::Tool
        } else if pane.runs_shell() {
            Self::Shell(pane.id)
        } else {
            Self::OtherProgram
        }
    }
}

async fn start_in_shown_pane(
    panes: &impl TerminalPaneClient,
    git_projects: &impl GitProjects,
    project: &Project,
    tool: TerminalTool,
    session_name: SessionName,
    shown: &TerminalPane,
) -> Result<EnsureTerminalToolSessionOk, EnsureTerminalToolSessionError> {
    let start = match ShownPane::from_pane(shown, tool) {
        ShownPane::Tool => TerminalToolStart::Running,
        ShownPane::OtherProgram => TerminalToolStart::OtherProgramInFront,
        ShownPane::Shell(pane) => {
            let command_line = tool_command_line(git_projects, project, tool).await?;
            panes
                .send_input(pane, &TerminalPaneInput::command(command_line))
                .await
                .map_err(|source| EnsureTerminalToolSessionError::Typing {
                    session: session_name.clone(),
                    source,
                })?;
            TerminalToolStart::Started
        }
    };
    Ok(EnsureTerminalToolSessionOk {
        session_name,
        created: false,
        start,
    })
}

/// The line that opens `project` in `tool`: gtl by the project's ID when it manages the project,
/// else on the repository of the project's directory.
async fn tool_command_line(
    git_projects: &impl GitProjects,
    project: &Project,
    tool: TerminalTool,
) -> Result<TerminalCommandLine, EnsureTerminalToolSessionError> {
    let id = project.id().clone();
    let launch = match tool {
        TerminalTool::Pwf => TerminalToolLaunch::Pwf { project: id },
        TerminalTool::Gtl => {
            let managed = git_projects.manages(&id).await.map_err(|source| {
                EnsureTerminalToolSessionError::GitProjects {
                    project: id.clone(),
                    source,
                }
            })?;
            if managed {
                TerminalToolLaunch::GtlProject { project: id }
            } else {
                TerminalToolLaunch::GtlDirectory {
                    directory: project.path().clone(),
                }
            }
        }
    };
    launch.command_line().map_err(
        |source| EnsureTerminalToolSessionError::UntypableDirectory {
            directory: project.path().clone(),
            source,
        },
    )
}
