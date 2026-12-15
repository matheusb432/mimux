use anyhow::Context as _;
use mimux_models::{FileIconTheme, SystemSettings};
use thiserror::Error;

#[derive(Debug)]
pub struct SetFileIconTheme {
    pub file_icon_theme: FileIconTheme,
}

#[derive(Debug, Error)]
pub enum SetFileIconThemeError {
    #[error(transparent)]
    Unexpected(#[from] anyhow::Error),
}

/// Saves the file icon theme used by every browser client.
#[cqrsy::command]
pub async fn execute(
    command: SetFileIconTheme,
    connection: &mut sqlx::SqliteConnection,
) -> Result<SystemSettings, SetFileIconThemeError> {
    let file_icon_theme = command.file_icon_theme;
    let row = sqlx::query_as!(
        super::SystemSettingsRow,
        r#"
        UPDATE system_settings
        SET file_icon_theme = ?1
        WHERE system_settings_id = 1
        RETURNING
            terminal_shell_lifecycle AS "terminal_shell_lifecycle!",
            autostart_enabled AS "autostart_enabled!: bool",
            file_icon_theme AS "file_icon_theme!",
            terminal_tab_title_mode AS "terminal_tab_title_mode!",
            keep_awake AS "keep_awake!",
            keep_awake_on_battery AS "keep_awake_on_battery!"
        "#,
        file_icon_theme.as_str(),
    )
    .fetch_all(connection)
    .await
    .context("saving file icon theme")?
    .pop()
    .context("global system settings row is missing")?;
    super::decode(&row).map_err(Into::into)
}
