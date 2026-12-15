use anyhow::Context as _;
use mimux_models::{SystemSettings, TerminalMultiplexer, TerminalShellLifecycle};
use thiserror::Error;

#[derive(Debug)]
pub struct SetTerminalShellLifecycle {
    pub terminal_shell_lifecycle: TerminalShellLifecycle,
}

#[derive(Debug, Error)]
pub enum SetTerminalShellLifecycleError {
    #[error("{} needs a Unix host", multiplexer.as_str())]
    UnsupportedHost { multiplexer: TerminalMultiplexer },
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
    // Windows cannot restore multiplexer sessions after a restart.
    if !cfg!(unix)
        && let Some(multiplexer) = terminal_shell_lifecycle.multiplexer()
    {
        return Err(SetTerminalShellLifecycleError::UnsupportedHost { multiplexer });
    }
    let row = sqlx::query_as!(
        super::SystemSettingsRow,
        r#"
        UPDATE system_settings
        SET terminal_shell_lifecycle = ?1
        WHERE system_settings_id = 1
        RETURNING
            terminal_shell_lifecycle AS "terminal_shell_lifecycle!",
            autostart_enabled AS "autostart_enabled!: bool",
            file_icon_theme AS "file_icon_theme!",
            terminal_tab_title_mode AS "terminal_tab_title_mode!",
            keep_awake AS "keep_awake!",
            keep_awake_on_battery AS "keep_awake_on_battery!"
        "#,
        terminal_shell_lifecycle.as_str(),
    )
    .fetch_all(connection)
    .await
    .context("saving terminal shell lifecycle")?
    .pop()
    .context("global system settings row is missing")?;
    super::decode(&row).map_err(Into::into)
}
