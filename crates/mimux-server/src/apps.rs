//! The local apps this server fronts, as its configuration lists them at startup.

use std::path::{Path, PathBuf};

use mimux_infra::apps::LocalAppProcesses;
use mimux_models::apps::LocalApps;

pub(crate) mod socket;

/// Reads `[[apps]]` from the user's configuration. A hermetic server reads only an explicit
/// `MIMUX_CONFIG`, and an unusable list serves no apps.
pub(crate) fn configured_apps(hermetic: bool) -> LocalApps {
    let override_path = std::env::var_os("MIMUX_CONFIG").filter(|path| !path.is_empty());
    if hermetic && override_path.is_none() {
        return LocalApps::default();
    }
    let apps = mimux_infra::remote_hosts::config_path(override_path)
        .map_err(anyhow::Error::new)
        .and_then(|path| mimux_infra::apps::read(Path::new(&path)).map_err(anyhow::Error::new));
    apps.unwrap_or_else(|error| {
        tracing::error!(error = format!("{error:#}"), "serving no local apps");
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
