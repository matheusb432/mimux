use clap::{Args, Subcommand};
use mimux_client::{MimuxClient, request};
use mimux_models::{
    FileIconTheme, TerminalShellLifecycle, TerminalTabTitleMode, connections::ConfiguredServerPort,
};
use mimux_wire::pb;
use serde_json::json;

use crate::{
    error::Error,
    output::{ExitCode, Outcome},
    rpc,
};

#[derive(Debug, Args)]
pub(crate) struct Arguments {
    #[arg(long, global = true)]
    json: bool,
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Change login autostart through the running server's native-service adapter.
    Autostart {
        #[command(subcommand)]
        command: crate::cli::AutostartCommand,
    },
    /// Get persisted settings and the active terminal lifecycle as JSON.
    Get,
    /// Select shell, tmux, or herdr-core for the next server start.
    ShellLifecycle {
        #[arg(value_parser = parse_lifecycle)]
        lifecycle: TerminalShellLifecycle,
    },
    /// Set `catppuccin_latte`, `catppuccin_macchiato`, or `material` for file icons.
    FileIconTheme {
        #[arg(value_parser = parse_icon_theme)]
        theme: FileIconTheme,
    },
    /// Set `name`, `terminal`, or `name_and_terminal` for what terminal tabs show.
    TerminalTabTitle {
        #[arg(value_parser = parse_tab_title_mode)]
        mode: TerminalTabTitleMode,
    },
}

fn parse_lifecycle(value: &str) -> Result<TerminalShellLifecycle, String> {
    TerminalShellLifecycle::try_from(value).map_err(|error| error.to_string())
}

fn parse_icon_theme(value: &str) -> Result<FileIconTheme, String> {
    FileIconTheme::try_from(value).map_err(|error| error.to_string())
}

fn parse_tab_title_mode(value: &str) -> Result<TerminalTabTitleMode, String> {
    TerminalTabTitleMode::try_from(value).map_err(|error| error.to_string())
}

pub(crate) async fn run(
    port: ConfiguredServerPort,
    arguments: Arguments,
) -> Result<Outcome, Error> {
    let client = crate::rpc::connect(port).await?;
    match arguments.command {
        Command::Autostart { command } => {
            let enabled = matches!(command, crate::cli::AutostartCommand::Enable);
            if enabled {
                client
                    .system_settings()
                    .enable_autostart(request(pb::EnableAutostartRequest {}))
                    .await
                    .map_err(|status| rpc::error(&status))?;
            } else {
                client
                    .system_settings()
                    .disable_autostart(request(pb::DisableAutostartRequest {}))
                    .await
                    .map_err(|status| rpc::error(&status))?;
            }
            if arguments.json {
                Outcome::json(ExitCode::Success, &json!({"autostart_enabled": enabled}))
            } else {
                Ok(Outcome::success(format!(
                    "Mimux autostart {}",
                    if enabled { "enabled" } else { "disabled" }
                )))
            }
        }
        Command::Get => get(&client).await,
        Command::ShellLifecycle { lifecycle } => {
            client
                .system_settings()
                .set_terminal_shell_lifecycle(request(pb::SetTerminalShellLifecycleRequest {
                    terminal_shell_lifecycle: i32::from(pb::TerminalShellLifecycle::from(
                        lifecycle,
                    )),
                }))
                .await
                .map_err(|status| rpc::error(&status))?;
            if arguments.json {
                Outcome::json(
                    ExitCode::Success,
                    &json!({"configured_terminal_shell_lifecycle": lifecycle.as_str()}),
                )
            } else {
                Ok(Outcome::success(format!(
                    "Configured terminal lifecycle: {}",
                    lifecycle.as_str()
                )))
            }
        }
        Command::FileIconTheme { theme } => {
            client
                .system_settings()
                .set_file_icon_theme(request(pb::SetFileIconThemeRequest {
                    file_icon_theme: i32::from(pb::FileIconTheme::from(theme)),
                }))
                .await
                .map_err(|status| rpc::error(&status))?;
            if arguments.json {
                Outcome::json(
                    ExitCode::Success,
                    &json!({"file_icon_theme": theme.as_str()}),
                )
            } else {
                Ok(Outcome::success(format!(
                    "Updated file icon theme: {}",
                    theme.as_str()
                )))
            }
        }
        Command::TerminalTabTitle { mode } => {
            client
                .system_settings()
                .set_terminal_tab_title_mode(request(pb::SetTerminalTabTitleModeRequest {
                    terminal_tab_title_mode: i32::from(pb::TerminalTabTitleMode::from(mode)),
                }))
                .await
                .map_err(|status| rpc::error(&status))?;
            if arguments.json {
                Outcome::json(
                    ExitCode::Success,
                    &json!({"terminal_tab_title_mode": mode.as_str()}),
                )
            } else {
                Ok(Outcome::success(format!(
                    "Updated terminal tab title: {}",
                    mode.as_str()
                )))
            }
        }
    }
}

async fn get(client: &MimuxClient) -> Result<Outcome, Error> {
    let settings = client
        .system_settings()
        .get_system_settings(request(pb::GetSystemSettingsRequest {}))
        .await
        .map_err(|status| rpc::error(&status))?
        .into_inner()
        .settings
        .ok_or_else(|| Error::Unexpected("Mimux omitted system settings".into()))?;
    let configured =
        mimux_wire::decode_terminal_shell_lifecycle(settings.configured_terminal_shell_lifecycle)
            .map_err(|error| Error::Unexpected(error.to_string()))?;
    let active =
        mimux_wire::decode_terminal_shell_lifecycle(settings.active_terminal_shell_lifecycle)
            .map_err(|error| Error::Unexpected(error.to_string()))?;
    let theme = mimux_wire::decode_file_icon_theme(settings.file_icon_theme)
        .map_err(|error| Error::Unexpected(error.to_string()))?;
    let tab_title_mode =
        mimux_wire::decode_terminal_tab_title_mode(settings.terminal_tab_title_mode)
            .map_err(|error| Error::Unexpected(error.to_string()))?;
    Outcome::json(
        ExitCode::Success,
        &json!({"configured_terminal_shell_lifecycle": configured.as_str(), "active_terminal_shell_lifecycle": active.as_str(), "autostart_enabled": settings.autostart_enabled, "file_icon_theme": theme.as_str(), "terminal_tab_title_mode": tab_title_mode.as_str()}),
    )
}
