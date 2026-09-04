use anyhow::Context as _;
use mimux_models::CmdPaletteAction;
use thiserror::Error;

use super::{CmdPaletteActionStoredDefinition, decode_cmd_palette_action};

#[derive(Debug)]
pub struct GetCmdPaletteActions;

#[derive(Debug, Error)]
pub enum GetCmdPaletteActionsError {
    #[error(transparent)]
    Unexpected(#[from] anyhow::Error),
}

#[cqrsy::query]
pub async fn execute(
    _: GetCmdPaletteActions,
    connection: &mut sqlx::SqliteConnection,
) -> Result<Vec<CmdPaletteAction>, GetCmdPaletteActionsError> {
    let rows = sqlx::query!(
        r#"
        SELECT
            cmd_palette_action_id AS "cmd_palette_action_id!",
            cmd_palette_action_kind AS "cmd_palette_action_kind!",
            display_name AS "display_name?",
            icon_id AS "icon_id!",
            color_override,
            keypress_key,
            keypress_modifier,
            terminal_text,
            terminal_text_submit AS "terminal_text_submit!: bool"
        FROM cmd_palette_action
        ORDER BY display_name COLLATE NOCASE, cmd_palette_action_id
        "#,
    )
    .fetch_all(connection)
    .await
    .context("reading command palette actions")?;

    rows.into_iter()
        .map(|row| {
            decode_cmd_palette_action(
                row.cmd_palette_action_id,
                &row.cmd_palette_action_kind,
                row.display_name,
                row.icon_id,
                row.color_override,
                CmdPaletteActionStoredDefinition {
                    keypress_key: row.keypress_key,
                    keypress_modifier: row.keypress_modifier,
                    terminal_text: row.terminal_text,
                    terminal_text_submit: row.terminal_text_submit,
                },
            )
        })
        .collect::<Result<_, _>>()
        .map_err(Into::into)
}
