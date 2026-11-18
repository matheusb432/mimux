use std::fmt;

use mimux_gui::{tab_terminal::HiddenRemoteStream, window_capabilities::WindowCapabilities};
use mimux_models::{connections::ConfiguredServerPort, ghostty::DesktopWindow};

/// Base of every role's application id.
const APPLICATION_ID_BASE: &str = "io.github.mimux.Gui";

/// A kind of top-level window. Each role is its own single-instance application per server
/// port, with its own application id, launcher entry, and log, so GNOME tracks, pins, and places
/// the roles independently.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum WindowRole {
    /// The session window, following the selected profile's saved tabs.
    Main,
    /// The drop-down window that Mimux's GNOME Shell extension docks and toggles, with its own
    /// sessions.
    Quake,
    /// The window a keybinding toggles, holding one Claude Code conversation per project and a
    /// plain one.
    Ask,
}

impl WindowRole {
    /// Segment between the base id and the port. The main window has none, so another role's id
    /// reads like `io.github.mimux.Gui.Quake.p7681`.
    const fn id_segment(self) -> Option<&'static str> {
        match self {
            Self::Main => None,
            Self::Quake => Some("Quake"),
            Self::Ask => Some("Ask"),
        }
    }

    pub(crate) const fn launcher_name(self) -> &'static str {
        match self {
            Self::Main => "Mimux",
            Self::Quake => "Mimux Quake",
            Self::Ask => "Mimux Ask",
        }
    }

    pub(crate) const fn log_name(self) -> &'static str {
        match self {
            Self::Main => "main",
            Self::Quake => "quake",
            Self::Ask => "ask",
        }
    }

    /// What the role's window offers around its terminals.
    pub(crate) const fn capabilities(self) -> WindowCapabilities {
        match self {
            Self::Main => WindowCapabilities::MAIN,
            Self::Quake => WindowCapabilities::QUAKE,
            Self::Ask => WindowCapabilities::ASK,
        }
    }

    /// Whether the window's close button hides it rather than closing it, keeping its
    /// conversations and renderer for the next summon; quitting closes it.
    pub(crate) const fn hides_on_close(self) -> bool {
        matches!(self, Self::Ask)
    }

    /// Whether Mimux Shell raises the window by its application id when it shows again. The
    /// quake shows through its own dock instead.
    pub(crate) const fn raised_by_shell(self) -> bool {
        matches!(self, Self::Ask)
    }

    /// Whether the role's hidden tabs on other hosts keep their attachments. The quake hides by
    /// minimizing and spends most of its time hidden, so its remote tabs stay attached while it
    /// runs and summoning it shows them at once; the other roles let theirs go after the grace
    /// period.
    pub(crate) const fn hidden_remote_stream(self) -> HiddenRemoteStream {
        match self {
            Self::Quake => HiddenRemoteStream::StaysAttached,
            Self::Main | Self::Ask => HiddenRemoteStream::DetachesAfterGrace,
        }
    }

    /// The window whose shader choices the role's terminals run.
    pub(crate) const fn desktop_window(self) -> DesktopWindow {
        match self {
            Self::Main => DesktopWindow::Main,
            Self::Quake => DesktopWindow::Quake,
            Self::Ask => DesktopWindow::Ask,
        }
    }

    /// The subcommand that launches the role after the global options; the main window has none.
    pub(crate) const fn subcommand(self) -> Option<&'static str> {
        match self {
            Self::Main => None,
            Self::Quake => Some("quake"),
            Self::Ask => Some("ask"),
        }
    }
}

/// A kind of top-level window: a terminal window role, or the git window, which shows the git
/// module's projects and diffs and holds no terminals. Each kind is its own single-instance
/// application per port, with its own application id, launcher entry, and log.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum WindowKind {
    Terminal(WindowRole),
    Git,
}

impl WindowKind {
    const fn id_segment(self) -> Option<&'static str> {
        match self {
            Self::Terminal(role) => role.id_segment(),
            Self::Git => Some("Git"),
        }
    }

    pub(crate) const fn launcher_name(self) -> &'static str {
        match self {
            Self::Terminal(role) => role.launcher_name(),
            Self::Git => "Mimux Git",
        }
    }

    pub(crate) const fn log_name(self) -> &'static str {
        match self {
            Self::Terminal(role) => role.log_name(),
            Self::Git => "git",
        }
    }

    /// The subcommand that launches the window after the global options; the main window has none.
    pub(crate) const fn subcommand(self) -> Option<&'static str> {
        match self {
            Self::Terminal(role) => role.subcommand(),
            Self::Git => Some("git"),
        }
    }
}

impl From<WindowRole> for WindowKind {
    fn from(role: WindowRole) -> Self {
        Self::Terminal(role)
    }
}

/// `GApplication` id of one role on one port. GNOME keys raising, startup notification, and
/// launcher entries on it, and `GApplication` derives the D-Bus name from it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct ApplicationId(String);

impl ApplicationId {
    pub(crate) fn new(kind: impl Into<WindowKind>, port: ConfiguredServerPort) -> Self {
        // A D-Bus name element cannot start with a digit, hence the `p` before the port.
        Self(match kind.into().id_segment() {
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
    fn other_windows_ids_differ_from_the_main_windows_and_stay_valid_bus_names() {
        let port = ConfiguredServerPort::try_new(7681).unwrap();
        for (role, expected, path) in [
            (
                WindowKind::from(WindowRole::Quake),
                "io.github.mimux.Gui.Quake.p7681",
                "/io/github/mimux/Gui/Quake/p7681",
            ),
            (
                WindowRole::Ask.into(),
                "io.github.mimux.Gui.Ask.p7681",
                "/io/github/mimux/Gui/Ask/p7681",
            ),
            (
                WindowKind::Git,
                "io.github.mimux.Gui.Git.p7681",
                "/io/github/mimux/Gui/Git/p7681",
            ),
        ] {
            let id = ApplicationId::new(role, port);
            assert_eq!(id.as_str(), expected);
            assert_eq!(id.object_path(), path);
            assert!(gtk4::gio::Application::id_is_valid(id.as_str()));
            assert_ne!(id, ApplicationId::new(WindowRole::Main, port));
        }
    }

    #[test]
    fn only_the_quake_keeps_hidden_remote_tabs_attached() {
        assert_eq!(
            WindowRole::Quake.hidden_remote_stream(),
            HiddenRemoteStream::StaysAttached
        );
        for role in [WindowRole::Main, WindowRole::Ask] {
            assert_eq!(
                role.hidden_remote_stream(),
                HiddenRemoteStream::DetachesAfterGrace,
                "{role:?}"
            );
        }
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
