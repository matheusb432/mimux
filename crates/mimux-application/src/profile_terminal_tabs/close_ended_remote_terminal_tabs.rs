use anyhow::Context as _;
use mimux_models::{ProjectMuxSessionName, RemoteHost, SessionName};

use crate::database;

#[derive(Debug)]
pub struct CloseEndedRemoteTerminalTabs<'listing> {
    pub host: RemoteHost,
    /// The sessions of the host's latest successful listing.
    pub running: &'listing [SessionName],
}

/// Closes the saved tabs of the host's indexed project sessions that its listing no longer shows
/// and reports whether any closed. Canonical sessions keep their tabs, since opening one
/// recreates its session.
#[cqrsy::command]
pub async fn execute(
    command: CloseEndedRemoteTerminalTabs<'_>,
    database: &sqlx::SqlitePool,
) -> anyhow::Result<bool> {
    let host = command.host.as_ref();
    let rows = sqlx::query!(
        r#"
        SELECT
            project_terminal_tab.project_id AS "project_id!",
            project_terminal_tab.session_name AS "session_name!",
            project.mux_session_name AS "mux_session_name!"
        FROM project_terminal_tab
        JOIN project ON project.project_id = project_terminal_tab.project_id
        WHERE project_terminal_tab.host = ?1
        "#,
        host,
    )
    .fetch_all(database)
    .await
    .context("reading saved remote terminal tabs")?;
    let mut ended = Vec::new();
    for row in rows {
        let canonical = ProjectMuxSessionName::try_new(row.mux_session_name)
            .context("validating stored project session name")?;
        let session_name = SessionName::try_new(row.session_name)
            .context("validating stored terminal session name")?;
        let numbered = canonical
            .session_index(&session_name)
            .is_some_and(|index| !index.is_canonical());
        if numbered && !command.running.contains(&session_name) {
            ended.push((row.project_id, session_name));
        }
    }
    if ended.is_empty() {
        return Ok(false);
    }

    let mut connection = database
        .acquire()
        .await
        .context("acquiring a connection to close ended remote terminal tabs")?;
    let mut transaction = database::begin_write(&mut connection)
        .await
        .context("starting ended remote terminal tabs close transaction")?;
    let mut closed_count = 0;
    for (project_id, session_name) in &ended {
        let session_name = session_name.as_ref();
        closed_count += sqlx::query!(
            "DELETE FROM project_terminal_tab \
             WHERE project_id = ?1 AND host = ?2 AND session_name = ?3",
            project_id,
            host,
            session_name,
        )
        .execute(&mut *transaction)
        .await
        .context("closing an ended remote terminal tab")?
        .rows_affected();
    }
    transaction
        .commit()
        .await
        .context("committing ended remote terminal tabs close transaction")?;
    Ok(closed_count > 0)
}
