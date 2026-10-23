use std::fmt;

use mimux_models::connections::ConfiguredServerPort;

/// Base of every role's application id.
const APPLICATION_ID_BASE: &str = "io.github.mimux.Gui";

/// A kind of top-level window. Each role is its own single-instance application per server
/// port, with its own application id, launcher entry, and log, so GNOME tracks, pins, and places
/// the roles independently.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum WindowRole {
    /// The session window, following the selected profile's saved tabs.
    Main,
    /// The drop-down window that the `quake-terminal` GNOME extension places and toggles, with
    /// its own sessions.
    Quake,
}

impl WindowRole {
    /// Segment between the base id and the port. The main window has none, so another role's id
    /// reads like `io.github.mimux.Gui.Quake.p7681`.
    const fn id_segment(self) -> Option<&'static str> {
        match self {
            Self::Main => None,
            Self::Quake => Some("Quake"),
        }
    }

    pub(crate) const fn launcher_name(self) -> &'static str {
        match self {
            Self::Main => "Mimux",
            Self::Quake => "Mimux Quake",
        }
    }

    pub(crate) const fn log_name(self) -> &'static str {
        match self {
            Self::Main => "main",
            Self::Quake => "quake",
        }
    }

    /// The subcommand that launches the role after the global options; the main window has none.
    pub(crate) const fn subcommand(self) -> Option<&'static str> {
        match self {
            Self::Main => None,
            Self::Quake => Some("quake"),
        }
    }
}

/// `GApplication` id of one role on one port. GNOME keys raising, startup notification, and
/// launcher entries on it, and `GApplication` derives the D-Bus name from it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct ApplicationId(String);

impl ApplicationId {
    pub(crate) fn new(role: WindowRole, port: ConfiguredServerPort) -> Self {
        // A D-Bus name element cannot start with a digit, hence the `p` before the port.
        Self(match role.id_segment() {
            Some(segment) => format!("{APPLICATION_ID_BASE}.{segment}.p{port}"),
            None => format!("{APPLICATION_ID_BASE}.p{port}"),
        })
    }

    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }

    /// Object path at which `GApplication` exports the application's actions.
    pub(crate) fn object_path(&self) -> String {
        format!("/{}", self.0.replace('.', "/"))
    }
}

impl fmt::Display for ApplicationId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quake_ids_differ_from_the_main_windows_and_stay_valid_bus_names() {
        let port = ConfiguredServerPort::try_new(7681).unwrap();
        let id = ApplicationId::new(WindowRole::Quake, port);
        assert_eq!(id.as_str(), "io.github.mimux.Gui.Quake.p7681");
        assert_eq!(id.object_path(), "/io/github/mimux/Gui/Quake/p7681");
        assert!(gtk4::gio::Application::id_is_valid(id.as_str()));
        assert_ne!(id, ApplicationId::new(WindowRole::Main, port));
    }

    #[test]
    fn main_window_ids_name_the_port_and_stay_valid_bus_names() {
        let port = ConfiguredServerPort::try_new(7681).unwrap();
        let id = ApplicationId::new(WindowRole::Main, port);
        assert_eq!(id.as_str(), "io.github.mimux.Gui.p7681");
        assert_eq!(id.object_path(), "/io/github/mimux/Gui/p7681");
        assert!(gtk4::gio::Application::id_is_valid(id.as_str()));
        assert_ne!(
            id,
            ApplicationId::new(
                WindowRole::Main,
                ConfiguredServerPort::try_new(7682).unwrap()
            )
        );
    }
}
