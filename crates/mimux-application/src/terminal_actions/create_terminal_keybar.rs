use anyhow::Context;
use mimux_models::{
    TerminalKeybarConfiguration,
    terminal_keybar::{TerminalKeybarId, TerminalKeybarTitle},
};

use super::{find_missing_terminal_action, replace_terminal_keybar::ReplaceTerminalKeybarError};
#[derive(Debug)]
pub struct CreateTerminalKeybar {
    pub title: TerminalKeybarTitle,
    pub configuration: TerminalKeybarConfiguration,
}
#[cqrsy::command]
pub async fn execute(
    command: CreateTerminalKeybar,
    connection: &mut sqlx::SqliteConnection,
) -> Result<TerminalKeybarId, ReplaceTerminalKeybarError> {
    let mut transaction = crate::database::begin_write(connection)
        .await
        .context("starting keybar creation")?;
    let count = sqlx::query_scalar!("SELECT COUNT(*) FROM terminal_keybar")
        .fetch_one(&mut *transaction)
        .await
        .context("counting keybars")?;
    if count >= 256 {
        return Err(ReplaceTerminalKeybarError::LimitReached);
    }
    if let Some(id) = find_missing_terminal_action(
        &mut transaction,
        command.configuration.placements().iter().copied(),
    )
    .await?
    {
        return Err(ReplaceTerminalKeybarError::TerminalActionNotFound(id));
    }
    let id = sqlx::query_scalar!("INSERT INTO terminal_keybar (title) VALUES (?1) RETURNING terminal_keybar_id AS `id!: i64`",command.title.as_ref()).fetch_all(&mut *transaction).await.context("creating keybar")?
        .pop().context("created keybar row is missing")?;
    for (position, action_id) in command.configuration.placements().iter().enumerate() {
        let position = i64::try_from(position).context("positioning keybar action")?;
        sqlx::query!("INSERT INTO terminal_keybar_action (terminal_keybar_id, position, terminal_action_id) VALUES (?1, ?2, ?3)",id,position,action_id.as_ref()).execute(&mut *transaction).await.context("creating keybar action")?;
    }
    let id = TerminalKeybarId::try_new(id).context("decoding created keybar identity")?;
    transaction
        .commit()
        .await
        .context("committing keybar creation")?;
    Ok(id)
}
