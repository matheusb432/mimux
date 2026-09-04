use anyhow::Context as _;
use mimux_models::{FileIconTheme, SystemSettings, TerminalShellLifecycle};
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
    let result = sqlx::query!(
        r#"
        UPDATE system_settings
        SET file_icon_theme = ?1
        WHERE system_settings_id = 1
        "#,
        file_icon_theme.as_str(),
    )
    .execute(&mut *connection)
    .await
    .context("saving file icon theme")?;
    if result.rows_affected() != 1 {
        return Err(anyhow::anyhow!("global system settings row is missing").into());
    }
    let row = sqlx::query!(
        r#"
        SELECT
            terminal_shell_lifecycle AS "terminal_shell_lifecycle!",
            autostart_enabled AS "autostart_enabled: bool"
        FROM system_settings
        WHERE system_settings_id = 1
        "#,
    )
    .fetch_optional(connection)
    .await
    .context("reading system settings after saving file icon theme")?
    .context("global system settings row is missing")?;
    let terminal_shell_lifecycle =
        TerminalShellLifecycle::try_from(row.terminal_shell_lifecycle.as_str())
            .context("validating stored terminal shell lifecycle")?;
    Ok(SystemSettings::new(
        terminal_shell_lifecycle,
        row.autostart_enabled,
        file_icon_theme,
    ))
}
