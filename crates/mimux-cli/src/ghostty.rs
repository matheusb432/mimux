//! The settings picker, a terminal UI that drives mimux-gui's session window through its settings
//! bus and changes server-owned resources through the gRPC client.

use clap::{Args, Subcommand, ValueEnum};
use mimux_models::connections::ConfiguredServerPort;

mod gui;
mod ui;

#[derive(Debug, Args)]
pub(crate) struct GhosttyArgs {
    #[command(subcommand)]
    command: GhosttyCommand,
}

#[derive(Debug, Args)]
struct SettingsArgs {
    /// The section the picker opens on.
    #[arg(long, value_enum, default_value_t = PickerSection::Sessions)]
    section: PickerSection,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, ValueEnum)]
pub(crate) enum PickerSection {
    Sessions,
    Profiles,
    Appearance,
    Usage,
    Pet,
    Ask,
}

#[derive(Debug, Subcommand)]
enum GhosttyCommand {
    /// Open the session, profile, appearance, usage, pet, and Ask picker for mimux-gui in this
    /// terminal.
    #[command(
        after_help = "Rebind picker keys under [ghostty.settings.keys] in Mimux's config.toml (override its location with MIMUX_CONFIG)."
    )]
    Settings(SettingsArgs),
}

pub(crate) async fn run(
    port: ConfiguredServerPort,
    args: GhosttyArgs,
    configuration: &crate::config::UserConfig,
) -> Result<crate::output::Outcome, crate::error::Error> {
    match args.command {
        GhosttyCommand::Settings(arguments) => {
            use std::io::IsTerminal as _;

            if !std::io::stdin().is_terminal() || !std::io::stdout().is_terminal() {
                return Err(crate::error::Error::InvalidInvocation(
                    "ghostty settings requires an interactive terminal on stdin and stdout"
                        .to_owned(),
                ));
            }
            let keymap = ui::Keymap::from_config(
                configuration.ghostty_settings_keys()?,
                configuration.path(),
            )?;
            ui::run(port, keymap, configuration, arguments.section)
                .await
                .map(|()| crate::output::Outcome::success(""))
                .map_err(|error| crate::error::Error::Unavailable(format!("{error:#}")))
        }
    }
}
