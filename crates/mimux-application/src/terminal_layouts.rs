pub mod create_terminal_layout;
pub mod delete_terminal_layout;
pub mod get_terminal_layouts;
pub mod list_cmd_palette_root_menus;
pub mod list_terminal_keybars;
pub mod set_default_terminal_layout;
pub mod set_terminal_tool_layout;
pub mod terminal_layout_store;
pub mod update_terminal_layout;

use anyhow::Context;
use mimux_models::terminal_layout::TerminalLayoutConfiguration;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum TerminalLayoutError {
    #[error("terminal layout not found")]
    NotFound,
    #[error("terminal layout title is already in use")]
    TitleAlreadyExists,
    #[error("terminal setup is in use")]
    InUse,
    #[error("terminal setup not found")]
    SetupNotFound,
    #[error("terminal layout limit reached")]
    LimitReached,
    #[error(transparent)]
    Unexpected(#[from] anyhow::Error),
}

pub(crate) fn write_error(error: sqlx::Error) -> TerminalLayoutError {
    match error
        .as_database_error()
        .map(sqlx::error::DatabaseError::kind)
    {
        Some(sqlx::error::ErrorKind::UniqueViolation) => TerminalLayoutError::TitleAlreadyExists,
        Some(sqlx::error::ErrorKind::ForeignKeyViolation) => TerminalLayoutError::InUse,
        _ => TerminalLayoutError::Unexpected(
            anyhow::Error::new(error).context("writing terminal layout"),
        ),
    }
}

async fn ensure_setups_exist(
    connection: &mut sqlx::SqliteConnection,
    configuration: &TerminalLayoutConfiguration,
) -> Result<(), TerminalLayoutError> {
    let menu_id = configuration.menu_id();
    let keybar_id = configuration.keybar_id();
    let controls_id = configuration.controls_id();
    let exists = sqlx::query_scalar!(
        "SELECT EXISTS(SELECT 1 FROM cmd_palette_menu WHERE cmd_palette_menu_id = ?1 AND root_cmd_palette_menu_id = ?1) AND EXISTS(SELECT 1 FROM terminal_keybar WHERE terminal_keybar_id = ?2) AND EXISTS(SELECT 1 FROM terminal_controls WHERE terminal_controls_id = ?3) AS `exists!: bool`",
        menu_id.as_ref(), keybar_id.as_ref(), controls_id.as_ref(),
    ).fetch_one(connection).await.context("resolving layout setups")?;
    if !exists {
        return Err(TerminalLayoutError::SetupNotFound);
    }
    Ok(())
}
