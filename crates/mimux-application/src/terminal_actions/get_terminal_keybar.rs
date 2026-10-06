use anyhow::Context;
use mimux_models::{
    TerminalActionId, TerminalKeybarConfiguration, terminal_keybar::TerminalKeybarId,
};
use sqlx::Acquire as _;
use thiserror::Error;

#[derive(Debug)]
pub struct GetTerminalKeybar {
    pub terminal_keybar_id: TerminalKeybarId,
}

#[derive(Debug, Error)]
pub enum GetTerminalKeybarError {
    #[error("terminal keybar not found: {0}")]
    KeybarNotFound(TerminalKeybarId),
    #[error(transparent)]
    Unexpected(#[from] anyhow::Error),
}

#[cqrsy::query]
pub async fn execute(
    query: GetTerminalKeybar,
    connection: &mut sqlx::SqliteConnection,
) -> Result<TerminalKeybarConfiguration, GetTerminalKeybarError> {
    let mut transaction = connection
        .begin()
        .await
        .context("starting terminal keybar read transaction")?;
    let keybar = load_terminal_keybar(&mut transaction, query.terminal_keybar_id)
        .await?
        .ok_or(GetTerminalKeybarError::KeybarNotFound(
            query.terminal_keybar_id,
        ))?;
    transaction
        .commit()
        .await
        .context("committing terminal keybar read transaction")?;
    Ok(keybar)
}

pub(super) async fn load_terminal_keybar(
    transaction: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    terminal_keybar_id: TerminalKeybarId,
) -> anyhow::Result<Option<TerminalKeybarConfiguration>> {
    let rows = sqlx::query!(
        r#"
        SELECT
            action.position AS "position?",
            action.terminal_action_id AS "terminal_action_id?"
        FROM terminal_keybar AS keybar
        LEFT JOIN terminal_keybar_action AS action
          ON action.terminal_keybar_id = keybar.terminal_keybar_id
        WHERE keybar.terminal_keybar_id = ?1
        ORDER BY action.position
        "#,
        terminal_keybar_id.as_ref(),
    )
    .fetch_all(&mut **transaction)
    .await
    .context("reading terminal keybar actions")?;
    if rows.is_empty() {
        return Ok(None);
    }
    let mut placements = Vec::with_capacity(rows.len());
    for row in rows {
        let Some(action_id) = row.terminal_action_id else {
            continue;
        };
        let expected_position =
            i64::try_from(placements.len()).context("counting terminal keybar actions")?;
        anyhow::ensure!(
            row.position == Some(expected_position),
            "stored terminal keybar has noncontiguous positions"
        );
        placements
            .push(TerminalActionId::try_new(action_id).context("decoding keybar action identity")?);
    }
    TerminalKeybarConfiguration::try_new(placements)
        .context("validating stored terminal keybar configuration")
        .map(Some)
}
