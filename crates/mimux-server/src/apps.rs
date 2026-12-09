//! The local apps this server fronts, as its configuration lists them at startup.

use std::path::PathBuf;

use mimux_infra::apps::LocalAppProcesses;
use mimux_models::apps::LocalApps;

use crate::config_file::ServerConfigPath;

pub(crate) mod socket;

/// Reads `[[apps]]` from the user's configuration; an unusable list serves no apps.
pub(crate) fn configured_apps(config_path: &ServerConfigPath) -> LocalApps {
    mimux_infra::apps::read(config_path.as_path()).unwrap_or_else(|error| {
        tracing::error!(
            error = format!("{:#}", anyhow::Error::new(error)),
            "serving no local apps"
        );
        LocalApps::default()
    })
}

/// Starts apps in `home`: directly when hermetic, else in their own user scope where the
/// platform has one, so they outlive this server.
pub(crate) fn compose_starter(hermetic: bool, home: PathBuf) -> LocalAppProcesses {
    if hermetic {
        LocalAppProcesses::direct(home)
    } else {
        LocalAppProcesses::production(home)
    }
}
