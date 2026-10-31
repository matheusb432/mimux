//! The settings window: every setting of the running pet in one place, each applied as soon as it
//! is picked, beside the accounts and peers his configuration lists. It steers the pet through
//! the desk's control socket and shows what the pet publishes, so changes made from the menus, the
//! tray, or the command line show up in it too.

mod preview;
mod window;

use std::process::{Command, Stdio};

use anyhow::Context;
use clap::Args;

use crate::{
    desk, executable,
    panel_window::{PlacementArguments, place::Placement},
};

#[derive(Args, Debug)]
pub struct SettingsArguments {
    #[command(flatten)]
    placement: PlacementArguments,
}

/// The command that opens the settings window, placed beside Clawd when the pet opens it.
pub fn settings_command(placement: Option<Placement>) -> Command {
    let mut command = executable::command();
    command.arg("settings");
    if let Some(placement) = placement {
        command.args(placement.arguments());
    }
    command
        // The window runs under X11 like Clawd, so it can stay above him.
        .env_remove("WAYLAND_DISPLAY")
        .stdin(Stdio::null());
    command
}

pub fn settings(arguments: &SettingsArguments) -> anyhow::Result<()> {
    if std::env::var_os("WAYLAND_DISPLAY").is_some() {
        let status = settings_command(arguments.placement.placement())
            .status()
            .context("could not start the settings window")?;
        anyhow::ensure!(status.success(), "the settings window failed: {status}");
        return Ok(());
    }
    window::run(window::SettingsSetup {
        runtime_directory: desk::runtime_directory()?,
        link: std::sync::Arc::new(crate::server_link::ServerLink::start()?),
        placement: arguments.placement.placement(),
        scale_factor: desk::panel_scale_factor(),
    })
}
