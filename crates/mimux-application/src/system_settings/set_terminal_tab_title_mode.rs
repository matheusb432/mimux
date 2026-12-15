use anyhow::Context as _;
use mimux_models::{SystemSettings, TerminalTabTitleMode};
use thiserror::Error;

#[derive(Debug)]
pub struct SetTerminalTabTitleMode {
    pub terminal_tab_title_mode: TerminalTabTitleMode,
}

#[derive(Debug, Error)]
pub enum SetTerminalTabTitleModeError {
    #[error(transparent)]
    Unexpected(#[from] anyhow::Error),
}

/// Saves what every client shows in its terminal tabs.
#[cqrsy::command]
pub async fn execute(
    command: SetTerminalTabTitleMode,
    connection: &mut sqlx::SqliteConnection,
) -> Result<SystemSettings, SetTerminalTabTitleModeError> {
    let terminal_tab_title_mode = command.terminal_tab_title_mode;
    let row = sqlx::query_as!(
        super::SystemSettingsRow,
        r#"
        UPDATE system_settings
        SET terminal_tab_title_mode = ?1
        WHERE system_settings_id = 1
        RETURNING
            terminal_shell_lifecycle AS "terminal_shell_lifecycle!",
            autostart_enabled AS "autostart_enabled!: bool",
            file_icon_theme AS "file_icon_theme!",
            terminal_tab_title_mode AS "terminal_tab_title_mode!",
            keep_awake AS "keep_awake!",
            keep_awake_on_battery AS "keep_awake_on_battery!"
        "#,
        terminal_tab_title_mode.as_str(),
    )
    .fetch_all(connection)
    .await
    .context("saving terminal tab title mode")?
    .pop()
    .context("global system settings row is missing")?;
    super::decode(&row).map_err(Into::into)
}
