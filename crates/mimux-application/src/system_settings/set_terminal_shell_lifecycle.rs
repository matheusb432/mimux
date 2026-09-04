use anyhow::Context as _;
use mimux_models::{FileIconTheme, SystemSettings, TerminalShellLifecycle};
use thiserror::Error;

#[derive(Debug)]
pub struct SetTerminalShellLifecycle {
    pub terminal_shell_lifecycle: TerminalShellLifecycle,
}

#[derive(Debug, Error)]
pub enum SetTerminalShellLifecycleError {
    #[error(transparent)]
    Unexpected(#[from] anyhow::Error),
}

/// Saves the terminal shell lifecycle selected for the next application start.
#[cqrsy::command]
pub async fn execute(
    command: SetTerminalShellLifecycle,
    connection: &mut sqlx::SqliteConnection,
) -> Result<SystemSettings, SetTerminalShellLifecycleError> {
    let terminal_shell_lifecycle = command.terminal_shell_lifecycle;
    let result = sqlx::query!(
        r#"
        UPDATE system_settings
        SET terminal_shell_lifecycle = ?1
        WHERE system_settings_id = 1
        "#,
        terminal_shell_lifecycle.as_str(),
    )
    .execute(&mut *connection)
    .await
    .context("saving terminal shell lifecycle")?;
    if result.rows_affected() != 1 {
        return Err(anyhow::anyhow!("global system settings row is missing").into());
    }
    let row = sqlx::query!(
        r#"
        SELECT
            autostart_enabled AS "autostart_enabled: bool",
            file_icon_theme AS "file_icon_theme!"
        FROM system_settings
        WHERE system_settings_id = 1
        "#,
    )
    .fetch_optional(connection)
    .await
    .context("reading system settings after saving terminal shell lifecycle")?
    .context("global system settings row is missing")?;
    let file_icon_theme = FileIconTheme::try_from(row.file_icon_theme.as_str())
        .context("validating stored file icon theme")?;
    Ok(SystemSettings::new(
        terminal_shell_lifecycle,
        row.autostart_enabled,
        file_icon_theme,
    ))
}
