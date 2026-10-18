use std::collections::HashSet;

use anyhow::Context as _;
use mimux_models::{ProjectMuxSessionName, SessionName};
use thiserror::Error;

use crate::{
    database,
    ports::terminal_activity_client::{TerminalActivityClient, TerminalActivityInspectionError},
};

#[derive(Debug)]
pub struct CloseEndedTerminalTabs;

#[derive(Debug, Error)]
pub enum CloseEndedTerminalTabsError {
    #[error("inspecting running terminal sessions")]
    Inspection(#[source] TerminalActivityInspectionError),
    #[error(transparent)]
    Unexpected(#[from] anyhow::Error),
}

/// Closes the saved tabs of this machine's indexed project sessions that no longer run and
/// reports whether any closed. Canonical sessions keep their tabs, since opening one recreates
/// its session.
///
/// Reading the tabs before inspecting the sessions keeps a tab saved for a newly created session
/// out of the candidates.
#[cqrsy::command]
pub async fn execute(
    _command: CloseEndedTerminalTabs,
    database: &sqlx::SqlitePool,
    client: &impl TerminalActivityClient,
) -> Result<bool, CloseEndedTerminalTabsError> {
    let rows = sqlx::query!(
        r#"
        SELECT
            project_terminal_tab.project_id AS "project_id!",
            project_terminal_tab.session_name AS "session_name!",
            project.mux_session_name AS "mux_session_name!"
        FROM project_terminal_tab
        JOIN project ON project.project_id = project_terminal_tab.project_id
        WHERE project_terminal_tab.host IS NULL
        "#,
    )
    .fetch_all(database)
    .await
    .context("reading saved terminal tabs")?;
    let mut indexed_tabs = Vec::new();
    for row in rows {
        let canonical = ProjectMuxSessionName::try_new(row.mux_session_name)
            .context("validating stored project session name")?;
        let session_name = SessionName::try_new(row.session_name)
            .context("validating stored terminal session name")?;
        if canonical
            .session_index(&session_name)
            .is_some_and(|index| !index.is_canonical())
        {
            indexed_tabs.push((row.project_id, session_name));
        }
    }
    if indexed_tabs.is_empty() {
        return Ok(false);
    }

    let running = client
        .inspect_panes()
        .await
        .map_err(CloseEndedTerminalTabsError::Inspection)?
        .into_iter()
        .map(|pane| pane.session_name)
        .collect::<HashSet<_>>();
    let ended = indexed_tabs
        .into_iter()
        .filter(|(_, session_name)| !running.contains(session_name))
        .collect::<Vec<_>>();
    if ended.is_empty() {
        return Ok(false);
    }

    let mut connection = database
        .acquire()
        .await
        .context("acquiring a connection to close ended terminal tabs")?;
    let mut transaction = database::begin_write(&mut connection)
        .await
        .context("starting ended terminal tabs close transaction")?;
    let mut closed_count = 0;
    for (project_id, session_name) in &ended {
        let session_name = session_name.as_ref();
        closed_count += sqlx::query!(
            "DELETE FROM project_terminal_tab \
             WHERE project_id = ?1 AND host IS NULL AND session_name = ?2",
            project_id,
            session_name,
        )
        .execute(&mut *transaction)
        .await
        .context("closing an ended terminal tab")?
        .rows_affected();
    }
    transaction
        .commit()
        .await
        .context("committing ended terminal tabs close transaction")?;
    Ok(closed_count > 0)
}
