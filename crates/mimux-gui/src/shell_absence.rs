//! What the quake and the Ask window say once Mimux Shell, the GNOME Shell extension, does not
//! answer them; [the quake's guide](../../../docs/gui/quake.md#without-mimux-shell) owns the
//! behavior.

use std::time::Duration;

use crate::window_role::WindowRole;

/// How long a window shows what it lacks without Mimux Shell.
pub(crate) const SHELL_ABSENCE_NOTICE_DURATION: Duration = Duration::from_secs(20);

/// The desktop as far as Mimux Shell goes, which only GNOME Shell loads.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum DesktopShell {
    Gnome,
    Other,
}

impl DesktopShell {
    /// Reads `XDG_CURRENT_DESKTOP`, a colon-separated list of desktop names such as
    /// `ubuntu:GNOME`; absent, it names no GNOME.
    pub(crate) fn from_current_desktop(current_desktop: Option<&str>) -> Self {
        let gnome = current_desktop.is_some_and(|desktops| {
            desktops
                .split(':')
                .any(|desktop| desktop.eq_ignore_ascii_case("GNOME"))
        });
        if gnome { Self::Gnome } else { Self::Other }
    }

    /// The desktop this process runs on.
    pub(crate) fn current() -> Self {
        Self::from_current_desktop(std::env::var("XDG_CURRENT_DESKTOP").ok().as_deref())
    }
}

/// What the window of `role` says once Mimux Shell did not answer it on `desktop`; absent when
/// the window lacks nothing there without it, as the Ask window, which presents itself, outside
/// GNOME.
pub(crate) const fn shell_absence_notice(
    role: WindowRole,
    desktop: DesktopShell,
) -> Option<&'static str> {
    match (role, desktop) {
        (WindowRole::Quake, DesktopShell::Gnome) => Some(
            "Mimux Shell is not running, so the quake does not dock, slide, or hide, and waiting \
             agents reach no top bar or notifications. Install and enable the GNOME Shell \
             extension as the quake's guide says.",
        ),
        (WindowRole::Quake, DesktopShell::Other) => Some(
            "Docking and desktop alerts need GNOME's Mimux Shell, so here the quake is an \
             ordinary window and waiting agents show only in its tab row. Bind a key to \
             `mimux-gui quake` to summon it.",
        ),
        (WindowRole::Ask, DesktopShell::Gnome) => Some(
            "Mimux Shell is not running, so a keybinding may not bring this window forward. \
             Install and enable the GNOME Shell extension as the quake's guide says.",
        ),
        (WindowRole::Ask, DesktopShell::Other) | (WindowRole::Main, _) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gnome_is_any_name_in_the_current_desktop_list() {
        for desktops in ["GNOME", "ubuntu:GNOME", "GNOME-Classic:GNOME", "gnome"] {
            assert_eq!(
                DesktopShell::from_current_desktop(Some(desktops)),
                DesktopShell::Gnome,
                "{desktops}"
            );
        }
        for desktops in ["Hyprland", "sway", "KDE", "GNOME-Flashback", ""] {
            assert_eq!(
                DesktopShell::from_current_desktop(Some(desktops)),
                DesktopShell::Other,
                "{desktops}"
            );
        }
        assert_eq!(
            DesktopShell::from_current_desktop(None),
            DesktopShell::Other
        );
    }

    #[test]
    fn the_quake_always_says_what_it_lacks_and_the_ask_window_only_on_gnome() {
        for desktop in [DesktopShell::Gnome, DesktopShell::Other] {
            assert!(shell_absence_notice(WindowRole::Quake, desktop).is_some());
            assert_eq!(shell_absence_notice(WindowRole::Main, desktop), None);
        }
        assert!(shell_absence_notice(WindowRole::Ask, DesktopShell::Gnome).is_some());
        assert_eq!(
            shell_absence_notice(WindowRole::Ask, DesktopShell::Other),
            None
        );
        assert!(
            shell_absence_notice(WindowRole::Quake, DesktopShell::Other)
                .is_some_and(|notice| notice.contains("`mimux-gui quake`")),
            "outside GNOME the quake names the command a desktop keybinding runs"
        );
    }
}
