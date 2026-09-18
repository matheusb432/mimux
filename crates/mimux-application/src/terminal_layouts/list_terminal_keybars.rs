use anyhow::Context;
use mimux_models::terminal_keybar::{TerminalKeybar, TerminalKeybarId, TerminalKeybarTitle};

use super::TerminalLayoutError;
#[derive(Debug)]
pub struct ListTerminalKeybars;
#[cqrsy::query]
pub async fn execute(
    _: ListTerminalKeybars,
    connection: &mut sqlx::SqliteConnection,
) -> Result<Vec<TerminalKeybar>, TerminalLayoutError> {
    sqlx::query!("SELECT terminal_keybar_id, title FROM terminal_keybar ORDER BY title, terminal_keybar_id LIMIT 257")
        .fetch_all(connection).await.context("listing terminal keybars")?.into_iter().map(|row| Ok(TerminalKeybar::new(
            TerminalKeybarId::try_new(row.terminal_keybar_id).context("decoding keybar identity")?,
            TerminalKeybarTitle::try_new(row.title).context("decoding keybar title")?,
        ))).collect::<anyhow::Result<_>>().map_err(Into::into)
}
