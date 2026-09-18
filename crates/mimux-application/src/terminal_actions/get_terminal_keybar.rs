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
    let keybar_exists = sqlx::query_scalar!(
        "SELECT EXISTS(SELECT 1 FROM terminal_keybar WHERE terminal_keybar_id = ?1) AS `exists!: bool`",
        terminal_keybar_id.as_ref(),
    )
    .fetch_one(&mut **transaction)
    .await
    .context("resolving terminal keybar")?;
    if !keybar_exists {
        return Ok(None);
    }
    let rows = sqlx::query!(
        r#"
        SELECT
            position AS "position!",
            terminal_action_id AS "terminal_action_id!"
        FROM terminal_keybar_action
        WHERE terminal_keybar_id = ?1
        ORDER BY position
        "#,
        terminal_keybar_id.as_ref(),
    )
    .fetch_all(&mut **transaction)
    .await
    .context("reading terminal keybar actions")?;
    let mut placements = Vec::with_capacity(rows.len());
    for row in rows {
        let expected_position =
            i64::try_from(placements.len()).context("counting terminal keybar actions")?;
        anyhow::ensure!(
            row.position == expected_position,
            "stored terminal keybar has noncontiguous positions"
        );
        placements.push(
            TerminalActionId::try_new(row.terminal_action_id)
                .context("decoding keybar action identity")?,
        );
    }
    TerminalKeybarConfiguration::try_new(placements)
        .context("validating stored terminal keybar configuration")
        .map(Some)
}
