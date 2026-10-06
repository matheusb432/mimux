//! Global application settings operations.

use anyhow::Context as _;
use mimux_models::{FileIconTheme, SystemSettings, TerminalShellLifecycle, TerminalTabTitleMode};

pub mod get_system_settings;
pub mod set_autostart;
pub mod set_file_icon_theme;
pub mod set_terminal_shell_lifecycle;
pub mod set_terminal_tab_title_mode;

struct SystemSettingsRow {
    terminal_shell_lifecycle: String,
    autostart_enabled: bool,
    file_icon_theme: String,
    terminal_tab_title_mode: String,
}

pub(crate) async fn load(
    connection: &mut sqlx::SqliteConnection,
) -> anyhow::Result<SystemSettings> {
    let row = sqlx::query_as!(
        SystemSettingsRow,
        r#"
        SELECT
            terminal_shell_lifecycle AS "terminal_shell_lifecycle!",
            autostart_enabled AS "autostart_enabled: bool",
            file_icon_theme AS "file_icon_theme!",
            terminal_tab_title_mode AS "terminal_tab_title_mode!"
        FROM system_settings
        WHERE system_settings_id = 1
        "#,
    )
    .fetch_optional(connection)
    .await
    .context("reading global system settings")?
    .context("global system settings row is missing")?;
    decode(&row)
}

fn decode(row: &SystemSettingsRow) -> anyhow::Result<SystemSettings> {
    let terminal_shell_lifecycle =
        TerminalShellLifecycle::try_from(row.terminal_shell_lifecycle.as_str())
            .context("validating stored terminal shell lifecycle")?;
    let file_icon_theme = FileIconTheme::try_from(row.file_icon_theme.as_str())
        .context("validating stored file icon theme")?;
    let terminal_tab_title_mode =
        TerminalTabTitleMode::try_from(row.terminal_tab_title_mode.as_str())
            .context("validating stored terminal tab title mode")?;
    Ok(SystemSettings::new(
        terminal_shell_lifecycle,
        row.autostart_enabled,
        file_icon_theme,
        terminal_tab_title_mode,
    ))
}
