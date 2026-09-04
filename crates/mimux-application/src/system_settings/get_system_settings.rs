use anyhow::Context as _;
use mimux_models::{FileIconTheme, SystemSettings, TerminalShellLifecycle};
use thiserror::Error;

#[derive(Debug)]
pub struct GetSystemSettings;

#[derive(Debug, Error)]
pub enum GetSystemSettingsError {
    #[error(transparent)]
    Unexpected(#[from] anyhow::Error),
}

/// Returns the global settings row.
#[cqrsy::query]
pub async fn execute(
    _query: GetSystemSettings,
    connection: &mut sqlx::SqliteConnection,
) -> Result<SystemSettings, GetSystemSettingsError> {
    let row = sqlx::query!(
        r#"
        SELECT
            terminal_shell_lifecycle AS "terminal_shell_lifecycle!",
            autostart_enabled AS "autostart_enabled: bool",
            file_icon_theme AS "file_icon_theme!"
        FROM system_settings
        WHERE system_settings_id = 1
        "#,
    )
    .fetch_optional(connection)
    .await
    .context("reading global system settings")?
    .context("global system settings row is missing")?;
    let terminal_shell_lifecycle =
        TerminalShellLifecycle::try_from(row.terminal_shell_lifecycle.as_str())
            .context("validating stored terminal shell lifecycle")?;
    let file_icon_theme = FileIconTheme::try_from(row.file_icon_theme.as_str())
        .context("validating stored file icon theme")?;
    Ok(SystemSettings::new(
        terminal_shell_lifecycle,
        row.autostart_enabled,
        file_icon_theme,
    ))
}
