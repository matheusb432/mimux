//! Terminal feature operations.

pub mod capture_terminal_session;
pub mod check_remote_terminal_session;
pub mod check_terminal_session;
pub mod delete_remote_terminal_session;
pub mod delete_terminal_session;
pub mod ensure_terminal_session;
pub mod ensure_terminal_tool_session;
pub mod get_terminal_catalog;
pub mod inspect_terminal_activity;
pub mod list_terminal_panes;
pub mod list_terminal_sessions;
pub mod open_remote_terminal;
pub mod open_terminal;
pub mod quick_read;
pub mod read_remote_host_wakes;
pub mod remote_host_admission;
pub mod resolve_terminal_path;
pub mod run_terminal_command;
pub mod send_terminal_input;
pub mod start_scratch_terminal_session;
pub mod wake_remote_host;

use std::sync::Arc;

use anyhow::Context as _;
use mimux_models::{
    ProjectMuxSessionName, ProjectPath, SessionName, TerminalShellLifecycle,
    find_project_session_owner,
};
use thiserror::Error;

use crate::ports::{
    FileSystemError, FileSystemErrorKind, FileSystemProbe, TerminalClient, TerminalClientError,
    TerminalTarget,
};

/// Bounds the names a new session tries when concurrent creators keep taking the chosen one
/// first.
pub(crate) const SESSION_CREATION_ATTEMPTS_MAX: usize = 4;

#[derive(Debug, Error)]
pub(crate) enum SessionCreationError {
    #[error(transparent)]
    Terminal(TerminalClientError),
    #[error("terminal worker failed")]
    Worker(#[source] tokio::task::JoinError),
}

/// Lists the running sessions' names off the asynchronous workers.
pub(crate) async fn live_session_names(
    terminal: &Arc<dyn TerminalClient>,
) -> Result<Vec<SessionName>, SessionCreationError> {
    let terminal = Arc::clone(terminal);
    tokio::task::spawn_blocking(move || terminal.session_names())
        .await
        .map_err(SessionCreationError::Worker)?
        .map_err(SessionCreationError::Terminal)
}

/// Creates a detached session in `directory` under the first of `candidates` that no concurrent
/// creator takes first; `None` when they took every one.
pub(crate) async fn create_first_free_session(
    terminal: &Arc<dyn TerminalClient>,
    candidates: Vec<SessionName>,
    directory: &ProjectPath,
) -> Result<Option<SessionName>, SessionCreationError> {
    for session_name in candidates {
        let terminal = Arc::clone(terminal);
        let (name, directory) = (session_name.clone(), directory.clone());
        match tokio::task::spawn_blocking(move || terminal.create(&name, &directory))
            .await
            .map_err(SessionCreationError::Worker)?
        {
            Ok(()) => return Ok(Some(session_name)),
            Err(TerminalClientError::AlreadyExists { .. }) => {}
            Err(error) => return Err(SessionCreationError::Terminal(error)),
        }
    }
    Ok(None)
}

/// Why a new session cannot start in the directory it names.
#[derive(Debug, Error)]
pub(crate) enum NewSessionDirectoryError {
    #[error("the directory {0} does not exist")]
    NotFound(ProjectPath),
    #[error("reading the directory {directory}")]
    Unreadable {
        directory: ProjectPath,
        #[source]
        source: FileSystemError,
    },
    #[error("the server knows no home directory for a new session; name its directory")]
    HomeUnavailable,
}

/// The directory a new session outside every project starts in: `directory`, else the home
/// directory, which must exist as a directory.
pub(crate) fn scratch_session_directory(
    file_system: &impl FileSystemProbe,
    directory: Option<ProjectPath>,
) -> Result<ProjectPath, NewSessionDirectoryError> {
    let directory = match directory {
        Some(directory) => directory,
        None => file_system
            .home_dir()
            .and_then(|home| ProjectPath::try_new(home).ok())
            .ok_or(NewSessionDirectoryError::HomeUnavailable)?,
    };
    existing_session_directory(file_system, directory)
}

/// Requires `directory` to exist as a directory, so a new session cannot start elsewhere.
pub(crate) fn existing_session_directory(
    file_system: &impl FileSystemProbe,
    directory: ProjectPath,
) -> Result<ProjectPath, NewSessionDirectoryError> {
    present_directory(file_system, directory).map_err(|error| match error {
        DirectoryPresenceError::Missing(directory) => NewSessionDirectoryError::NotFound(directory),
        DirectoryPresenceError::Unreadable { directory, source } => {
            NewSessionDirectoryError::Unreadable { directory, source }
        }
    })
}

/// Why a directory a session would start in cannot hold it.
#[derive(Debug, Error)]
pub(crate) enum DirectoryPresenceError {
    /// Nothing, or something other than a directory, is at the path.
    #[error("the directory {0} does not exist")]
    Missing(ProjectPath),
    #[error("reading the directory {directory}")]
    Unreadable {
        directory: ProjectPath,
        #[source]
        source: FileSystemError,
    },
}

/// Requires `directory` to exist as a directory on this machine.
pub(crate) fn present_directory(
    file_system: &impl FileSystemProbe,
    directory: ProjectPath,
) -> Result<ProjectPath, DirectoryPresenceError> {
    match file_system.metadata(directory.as_path()) {
        Ok(metadata) if metadata.is_dir => Ok(directory),
        Ok(_) => Err(DirectoryPresenceError::Missing(directory)),
        Err(error) if error.kind == FileSystemErrorKind::NotFound => {
            Err(DirectoryPresenceError::Missing(directory))
        }
        Err(source) => Err(DirectoryPresenceError::Unreadable { directory, source }),
    }
}

struct ProjectShellConfiguration {
    canonical_session_name: ProjectMuxSessionName,
    directory: ProjectPath,
}

async fn project_shell_target(
    database: &sqlx::SqlitePool,
    session_name: SessionName,
) -> anyhow::Result<Option<TerminalTarget>> {
    let rows = sqlx::query!(
        r#"
        SELECT
            mux_session_name AS "mux_session_name!",
            directory AS "directory!"
        FROM project
        WHERE paused_at IS NULL AND unmanaged_at IS NULL
        ORDER BY project_id
        "#,
    )
    .fetch_all(database)
    .await
    .context("reading project shell targets")?;
    let configurations = rows
        .into_iter()
        .map(|row| {
            Ok(ProjectShellConfiguration {
                canonical_session_name: ProjectMuxSessionName::try_new(row.mux_session_name)
                    .context("validating stored project shell session name")?,
                directory: ProjectPath::try_new(row.directory.into())
                    .context("validating stored project shell directory")?,
            })
        })
        .collect::<anyhow::Result<Vec<_>>>()?;

    Ok(
        find_project_session_owner(&configurations, &session_name, |configuration| {
            &configuration.canonical_session_name
        })
        .map(|(configuration, _)| TerminalTarget::ProjectShell {
            session_name,
            directory: configuration.directory.clone(),
        }),
    )
}

async fn resolve_terminal_target(
    lifecycle: TerminalShellLifecycle,
    database: &sqlx::SqlitePool,
    session_name: SessionName,
) -> anyhow::Result<Option<TerminalTarget>> {
    match lifecycle {
        TerminalShellLifecycle::Multiplexer(_) => {
            Ok(Some(TerminalTarget::MultiplexerSession { session_name }))
        }
        TerminalShellLifecycle::Shell => project_shell_target(database, session_name).await,
    }
}

#[cfg(test)]
mod tests {
    use sqlx::sqlite::SqlitePoolOptions;

    use super::*;

    async fn project_pool() -> sqlx::SqlitePool {
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        sqlx::query(
            "CREATE TABLE project (\
                project_id TEXT PRIMARY KEY,\
                mux_session_name TEXT NOT NULL,\
                directory TEXT NOT NULL,\
                paused_at INTEGER,\
                unmanaged_at TEXT\
            )",
        )
        .execute(&pool)
        .await
        .unwrap();
        pool
    }

    async fn insert_project(
        pool: &sqlx::SqlitePool,
        project_id: &str,
        mux_session_name: &str,
        directory: &str,
        paused_at: Option<i64>,
    ) {
        sqlx::query(
            "INSERT INTO project (project_id, mux_session_name, directory, paused_at) \
             VALUES (?1, ?2, ?3, ?4)",
        )
        .bind(project_id)
        .bind(mux_session_name)
        .bind(directory)
        .bind(paused_at)
        .execute(pool)
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn shell_targets_follow_active_projects_and_preserve_canonical_ownership() {
        let pool = project_pool().await;
        insert_project(&pool, "WORK", "work", "/projects/work", None).await;
        insert_project(&pool, "ONE", "work-1", "/projects/one", None).await;
        insert_project(&pool, "OFF", "paused", "/projects/off", Some(1)).await;

        for (name, directory) in [
            ("work", Some("/projects/work")),
            ("work-1", Some("/projects/one")),
            ("work-2", Some("/projects/work")),
            ("work-37", Some("/projects/work")),
            ("work-1-4", Some("/projects/one")),
            ("work-01", None),
            ("paused", None),
            ("paused-1", None),
        ] {
            let session_name = SessionName::try_new(name.to_owned()).unwrap();
            let expected = directory.map(|directory| TerminalTarget::ProjectShell {
                session_name: session_name.clone(),
                directory: ProjectPath::try_new(directory.into()).unwrap(),
            });
            assert_eq!(
                resolve_terminal_target(TerminalShellLifecycle::Shell, &pool, session_name)
                    .await
                    .unwrap(),
                expected,
                "session {name}"
            );
        }
    }

    #[tokio::test]
    async fn shell_target_resolution_rejects_unmanaged_names() {
        let pool = project_pool().await;

        let target = resolve_terminal_target(
            TerminalShellLifecycle::Shell,
            &pool,
            SessionName::try_new("unmanaged".to_owned()).unwrap(),
        )
        .await
        .unwrap();

        assert_eq!(target, None);
    }
}
