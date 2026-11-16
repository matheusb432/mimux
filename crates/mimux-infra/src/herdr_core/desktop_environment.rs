//! The desktop session's variables, which each herdr-core terminal takes from the user's systemd
//! manager as it starts. Mimux can start before the desktop session does, as at boot, and a new
//! login changes them, while the core keeps the environment it started with.

use std::{collections::BTreeMap, process::Command, time::Duration};

use serde::Deserialize;

use crate::child_process_log::{ChildProcessVerbosity, run_logged_output_within};

/// The variables `harbor desktop session sync-tmux` gives tmux panes: the Wayland and Xwayland
/// displays with their authority, and the session's kind, which clipboard, link, and image tools
/// read.
const DESKTOP_VARIABLES: [&str; 6] = [
    "DISPLAY",
    "WAYLAND_DISPLAY",
    "XAUTHORITY",
    "XDG_RUNTIME_DIR",
    "XDG_SESSION_TYPE",
    "XDG_CURRENT_DESKTOP",
];

/// Bounds the read of the user manager's environment.
const READ_DURATION_MAX: Duration = Duration::from_secs(2);

/// The desktop variables the user manager holds; empty before a desktop login.
#[derive(Debug, Default, Eq, PartialEq)]
pub(super) struct DesktopEnvironment {
    variables: BTreeMap<String, String>,
}

/// What `busctl --json=short get-property` prints for the manager's string-array `Environment`.
#[derive(Deserialize)]
struct EnvironmentProperty {
    data: Vec<String>,
}

impl DesktopEnvironment {
    /// Reads the user manager's environment through `busctl`; a failed read leaves it empty, and
    /// terminals then start with the core's own variables.
    pub(super) fn from_user_manager(busctl: &str) -> Self {
        let read = run_logged_output_within(
            Command::new(busctl).args([
                "--user",
                "--json=short",
                "get-property",
                "org.freedesktop.systemd1",
                "/org/freedesktop/systemd1",
                "org.freedesktop.systemd1.Manager",
                "Environment",
            ]),
            ChildProcessVerbosity::Debug,
            READ_DURATION_MAX,
        )
        .map_err(anyhow::Error::from)
        .and_then(|output| {
            anyhow::ensure!(
                output.status.success(),
                "busctl failed with {}: {}",
                output.status,
                String::from_utf8_lossy(&output.stderr).trim()
            );
            Self::from_busctl_json(&output.stdout)
        });
        read.unwrap_or_else(|error| {
            tracing::warn!(
                error = format!("{error:#}"),
                "new herdr-core terminals start without the desktop session's current variables"
            );
            Self::default()
        })
    }

    fn from_busctl_json(output: &[u8]) -> anyhow::Result<Self> {
        let property: EnvironmentProperty = serde_json::from_slice(output)?;
        let variables = property
            .data
            .into_iter()
            .filter_map(|assignment| {
                let (name, value) = assignment.split_once('=')?;
                (DESKTOP_VARIABLES.contains(&name) && !value.is_empty())
                    .then(|| (name.to_owned(), value.to_owned()))
            })
            .collect();
        Ok(Self { variables })
    }

    pub(super) fn into_variables(self) -> BTreeMap<String, String> {
        self.variables
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_only_the_desktop_variables_the_manager_sets() {
        let desktop = DesktopEnvironment::from_busctl_json(
            br#"{"type":"as","data":["HOME=/home/user","WAYLAND_DISPLAY=wayland-0","XAUTHORITY=/run/user/1000/.auth a=b","DISPLAY=","SECRET=kept out"]}"#,
        )
        .unwrap();

        assert_eq!(
            desktop.into_variables(),
            BTreeMap::from([
                ("WAYLAND_DISPLAY".to_owned(), "wayland-0".to_owned()),
                (
                    "XAUTHORITY".to_owned(),
                    "/run/user/1000/.auth a=b".to_owned()
                ),
            ])
        );
    }

    #[test]
    fn rejects_output_that_is_not_the_environment_property() {
        assert!(DesktopEnvironment::from_busctl_json(b"Failed to connect to bus").is_err());
    }
}
