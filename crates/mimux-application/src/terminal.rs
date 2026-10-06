//! Terminal feature operations.

use std::collections::HashSet;

pub mod check_terminal_session;
pub mod delete_terminal_session;
pub mod inspect_terminal_activity;
pub mod list_terminal_sessions;
pub mod open_terminal;
pub mod quick_read;

use anyhow::Context as _;
use mimux_models::{ProjectMuxSessionName, ProjectPath, SessionName, TerminalShellLifecycle};

use crate::ports::TerminalTarget;

struct ProjectShellConfiguration {
    canonical_session_name: ProjectMuxSessionName,
    directory: ProjectPath,
}

async fn project_shell_targets(database: &sqlx::SqlitePool) -> anyhow::Result<Vec<TerminalTarget>> {
    let rows = sqlx::query!(
        r#"
        SELECT
            mux_session_name AS "mux_session_name!",
            directory AS "directory!"
        FROM project
        WHERE paused_at IS NULL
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
    let canonical_names = configurations
        .iter()
        .map(|configuration| SessionName::from(configuration.canonical_session_name.clone()))
        .collect::<HashSet<_>>();

    Ok(configurations
        .into_iter()
        .flat_map(|configuration| {
            let directory = configuration.directory;
            configuration
                .canonical_session_name
                .allowed_session_names()
                .into_iter()
                .enumerate()
                .filter(|(index, session_name)| {
                    *index == 0 || !canonical_names.contains(session_name)
                })
                .map(move |(_, session_name)| TerminalTarget::ProjectShell {
                    session_name,
                    directory: directory.clone(),
                })
        })
        .collect())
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
        TerminalShellLifecycle::Shell => Ok(project_shell_targets(database)
            .await?
            .into_iter()
            .find(|target| target.session_name() == &session_name)),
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
                paused_at INTEGER\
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

        let targets = project_shell_targets(&pool).await.unwrap();
        let names = targets
            .iter()
            .map(|target| target.session_name().as_ref())
            .collect::<Vec<_>>();
        assert_eq!(names, ["work-1", "work-1-1", "work-1-2", "work", "work-2"]);
        assert_eq!(
            targets
                .iter()
                .find(|target| target.session_name().as_ref() == "work")
                .unwrap(),
            &TerminalTarget::ProjectShell {
                session_name: SessionName::try_new("work".to_owned()).unwrap(),
                directory: ProjectPath::try_new("/projects/work".into()).unwrap(),
            }
        );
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
