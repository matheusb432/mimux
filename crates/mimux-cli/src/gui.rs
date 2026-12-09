//! The settings picker, a terminal UI that drives mimux-gui's session window through its settings
//! bus and changes server-owned resources through the gRPC client.

use clap::{Args, Subcommand, ValueEnum};
use mimux_models::connections::ConfiguredServerPort;

mod launcher;
mod ui;

#[derive(Debug, Args)]
pub(crate) struct Arguments {
    #[command(subcommand)]
    command: GuiCommand,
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
enum GuiCommand {
    /// Open the session, profile, appearance, usage, pet, and Ask picker for mimux-gui in this
    /// terminal.
    #[command(
        after_help = "Rebind picker keys under [gui.settings.keys] in Mimux's config.toml (override its location with MIMUX_CONFIG)."
    )]
    Settings(SettingsArgs),
}

pub(crate) async fn run(
    port: ConfiguredServerPort,
    args: Arguments,
    configuration: &crate::config::UserConfig,
) -> Result<crate::output::Outcome, crate::error::Error> {
    match args.command {
        GuiCommand::Settings(arguments) => {
            use std::io::IsTerminal as _;

            if !std::io::stdin().is_terminal() || !std::io::stdout().is_terminal() {
                return Err(crate::error::Error::InvalidInvocation(
                    "gui settings requires an interactive terminal on stdin and stdout".to_owned(),
                ));
            }
            let keys = configuration.gui_settings_keys()?;
            let keymap = ui::Keymap::from_config(keys.as_ref(), configuration.path())?;
            ui::run(port, keymap, configuration, arguments.section)
                .await
                .map(|()| crate::output::Outcome::success(""))
                .map_err(|error| crate::error::Error::Unavailable(format!("{error:#}")))
        }
    }
}
