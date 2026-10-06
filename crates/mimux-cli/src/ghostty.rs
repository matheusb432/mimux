use std::path::PathBuf;

use clap::{Args, Subcommand};
#[cfg(target_os = "linux")]
use mimux_infra::ghostty::{control::StopOutcome, controller::DesktopRequestError};
use mimux_models::connections::ConfiguredServerPort;
#[cfg(target_os = "linux")]
use supervisor::Supervision;

#[cfg(target_os = "linux")]
mod binary;
#[cfg(target_os = "linux")]
mod desktop;
#[cfg(target_os = "linux")]
mod open;
mod setup;
#[cfg(target_os = "linux")]
mod supervisor;
#[cfg(target_os = "linux")]
mod ui;

#[derive(Debug, Args)]
#[command(
    after_help = "Run `mimux ghostty setup` to install the dedicated renderer without a repository checkout."
)]
pub(crate) struct GhosttyArgs {
    #[command(subcommand)]
    command: GhosttyCommand,
}

#[derive(Debug, Args)]
#[command(
    after_help = "Configure [ghostty] binary in Mimux's config.toml (override its location with MIMUX_CONFIG).\nExecutable precedence: --binary, MIMUX_GHOSTTY_BINARY, ghostty.binary, managed bundle.\nThe executable must include the Mimux control extension; ordinary Ghostty is incompatible."
)]
struct OpenArgs {
    /// Select a desktop profile by name or ID; independent of the phone profile.
    #[arg(long)]
    profile: Option<String>,
    /// Path to the Ghostty build with the Mimux control extension.
    #[arg(long)]
    binary: Option<PathBuf>,
}

#[derive(Debug, Subcommand)]
enum GhosttyCommand {
    /// Start the managed desktop in the background and confirm it is up, or focus it when open.
    Open(OpenArgs),
    /// Build and install the dedicated renderer, then save its path in config.toml.
    Setup(setup::SetupArgs),
    /// Stop the managed desktop, preserving saved tabs and terminal sessions.
    Stop,
    /// Open the profile, session, and appearance picker in this terminal.
    #[command(
        after_help = "Rebind picker keys under [ghostty.settings.keys] in Mimux's config.toml (override its location with MIMUX_CONFIG)."
    )]
    Settings,
    /// Print the running desktop's state as JSON.
    Status,
    /// Run the desktop companion that `open` starts in the background.
    #[command(hide = true)]
    Companion(OpenArgs),
}

pub(crate) async fn run(
    port: ConfiguredServerPort,
    args: GhosttyArgs,
    configuration: &mut crate::config::UserConfig,
) -> Result<crate::output::Outcome, crate::error::Error> {
    #[cfg(target_os = "linux")]
    {
        let result = match args.command {
            GhosttyCommand::Open(arguments) => {
                let binary = binary::resolve(arguments.binary, configuration)?;
                return open::run(port, arguments.profile, &binary, configuration.path()).await;
            }
            GhosttyCommand::Setup(arguments) => {
                return setup::run(port, arguments, configuration).await;
            }
            GhosttyCommand::Stop => {
                mimux_infra::ghostty::control::stop(port.get())
                    .await
                    .map(|outcome| match outcome {
                        StopOutcome::Stopped => "Ghostty desktop stopped.".to_owned(),
                        StopOutcome::NotRunning => "Ghostty desktop is not running.".to_owned(),
                    })
            }
            GhosttyCommand::Settings => {
                let keymap = ui::Keymap::from_config(
                    configuration.ghostty_settings_keys()?,
                    configuration.path(),
                )?;
                ui::run(port, keymap, configuration)
                    .await
                    .map(|()| String::new())
            }
            GhosttyCommand::Status => {
                let state = desktop::state(port)
                    .await
                    .map_err(desktop_request_failure)?;
                serde_json::to_string_pretty(&state).map_err(anyhow::Error::from)
            }
            GhosttyCommand::Companion(arguments) => {
                let binary = binary::resolve(arguments.binary, configuration)?;
                supervisor::run(port, arguments.profile, &binary, configuration.path())
                    .await
                    .map(|supervision| match supervision {
                        Supervision::FocusedExisting => {
                            "Ghostty desktop is already open; focused it.".to_owned()
                        }
                        Supervision::Ended => String::new(),
                    })
            }
        };
        result
            .map(crate::output::Outcome::success)
            .map_err(|error| crate::error::Error::Unavailable(format!("{error:#}")))
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (port, args, configuration);
        Err(crate::error::Error::Unavailable(
            "the managed Ghostty client currently supports Linux".to_owned(),
        ))
    }
}

#[cfg(target_os = "linux")]
fn desktop_request_failure(error: DesktopRequestError) -> crate::error::Error {
    match error {
        DesktopRequestError::NotRunning => crate::error::Error::Unavailable(
            "the Ghostty desktop is not running; start it with `mimux ghostty open`".to_owned(),
        ),
        DesktopRequestError::Failed(error) => {
            crate::error::Error::Unavailable(format!("{error:#}"))
        }
    }
}
