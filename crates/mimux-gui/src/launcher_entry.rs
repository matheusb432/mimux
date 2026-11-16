use std::{
    io,
    path::{Path, PathBuf},
};

use anyhow::Context as _;
use mimux_gui::atomic_write::write_if_changed;
use mimux_models::connections::ConfiguredServerPort;
use mimux_wire::desktop_entry::{DesktopAction, DesktopEntry};

use crate::window_role::{ApplicationId, WindowRole};

/// The quake and Ask entries' action that the GNOME Shell extension runs to start their window
/// hidden.
pub(crate) const BACKGROUND_ACTION: &str = "background";

/// One role's logo, which the role's entries name by its absolute path.
#[derive(Clone, Copy, Debug)]
struct LauncherIcon {
    file_name: &'static str,
    svg: &'static [u8],
}

impl LauncherIcon {
    /// Directory of the logos relative to the user data directory.
    const DIRECTORY: &str = "icons/hicolor/scalable/apps";

    const fn for_role(role: WindowRole) -> Self {
        match role {
            WindowRole::Main => Self {
                file_name: "io.github.mimux.Mimux.svg",
                svg: include_bytes!("launcher_entry/main.svg"),
            },
            WindowRole::Quake => Self {
                file_name: "io.github.mimux.Mimux.Quake.svg",
                svg: include_bytes!("launcher_entry/quake.svg"),
            },
            WindowRole::Ask => Self {
                file_name: "io.github.mimux.Mimux.Ask.svg",
                svg: include_bytes!("launcher_entry/ask.svg"),
            },
        }
    }

    fn path(self, data: &Path) -> PathBuf {
        data.join(Self::DIRECTORY).join(self.file_name)
    }
}

/// The launcher entry for one role on one port, ready to write beneath the user data directory.
pub(crate) struct LauncherEntry {
    path: PathBuf,
    contents: String,
    icon: PathBuf,
    icon_svg: &'static [u8],
}

impl LauncherEntry {
    /// The entry runs `executable` with the same configuration and port, so a launcher click, or
    /// for the quake and Ask windows the GNOME extension, raises or starts this role's window. Only
    /// the session window's entry shows in application menus: the extension launches the quake,
    /// since it places the window, and a keybinding toggles the Ask window.
    pub(crate) fn new(
        role: WindowRole,
        id: &ApplicationId,
        port: ConfiguredServerPort,
        executable: &Path,
        configuration: &Path,
        data: &Path,
    ) -> anyhow::Result<Self> {
        let launcher_icon = LauncherIcon::for_role(role);
        let icon = launcher_icon.path(data);
        let utf8 = |path: &Path, name: &str| {
            path.to_str()
                .map(str::to_owned)
                .with_context(|| format!("the {name} path `{}` is not UTF-8", path.display()))
        };
        let executable = utf8(executable, "executable")?;
        let configuration = format!(
            "MIMUX_CONFIG={}",
            utf8(&std::path::absolute(configuration)?, "configuration")?
        );
        let port = port.to_string();
        let mut exec = vec!["env", &configuration, &executable, "--port", &port];
        exec.extend(role.subcommand());
        let background_exec: Vec<&str> = exec.iter().copied().chain(["--background"]).collect();
        let background = [DesktopAction {
            id: BACKGROUND_ACTION,
            name: "Start hidden",
            exec: &background_exec,
        }];
        let entry = DesktopEntry {
            name: role.launcher_name(),
            comment: &match role {
                WindowRole::Main => format!("Native terminal for the Mimux server on port {port}"),
                WindowRole::Quake => {
                    format!("Drop-down terminal for the Mimux server on port {port}")
                }
                WindowRole::Ask => {
                    format!("Claude Code conversations for the Mimux server on port {port}")
                }
            },
            exec: &exec,
            try_exec: &executable,
            icon: &utf8(&icon, "icon")?,
            window_class: id.as_str(),
            hidden: role != WindowRole::Main,
            actions: if role == WindowRole::Main {
                &[]
            } else {
                &background
            },
        };
        Ok(Self {
            path: data.join(entry.path()),
            contents: entry.encode(),
            icon,
            icon_svg: launcher_icon.svg,
        })
    }

    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    /// Writes the entry only when it is absent; [`Self::refresh`] applies changes later.
    pub(crate) fn register_if_missing(&self) -> io::Result<()> {
        if self.path.try_exists()? {
            return Ok(());
        }
        self.refresh()
    }

    /// Rewrites a changed entry. Call it only once the window is closed: GNOME Shell keeps an open
    /// window bound to the entry it loaded, and a rewrite would separate the window from its
    /// pinned launcher.
    pub(crate) fn refresh(&self) -> io::Result<()> {
        write_if_changed(&self.icon, self.icon_svg)?;
        write_if_changed(&self.path, self.contents.as_bytes())
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    fn entry(data: &Path) -> LauncherEntry {
        role_entry(WindowRole::Main, data)
    }

    fn role_entry(role: WindowRole, data: &Path) -> LauncherEntry {
        let port = ConfiguredServerPort::try_new(7681).unwrap();
        LauncherEntry::new(
            role,
            &ApplicationId::new(role, port),
            port,
            Path::new("/opt/mimux/bin/mimux-gui"),
            Path::new("/home/dev/.config/mimux/config.toml"),
            data,
        )
        .unwrap()
    }

    #[test]
    fn the_entry_is_named_after_the_application_id_and_relaunches_the_same_port() {
        let data = Path::new("/home/dev/.local/share");
        let entry = entry(data);
        assert_eq!(
            entry.path(),
            data.join("applications/io.github.mimux.Gui.p7681.desktop")
        );
        for line in [
            "Exec=env MIMUX_CONFIG=/home/dev/.config/mimux/config.toml /opt/mimux/bin/mimux-gui --port 7681",
            "StartupWMClass=io.github.mimux.Gui.p7681",
            "Icon=/home/dev/.local/share/icons/hicolor/scalable/apps/io.github.mimux.Mimux.svg",
        ] {
            assert!(
                entry.contents.lines().any(|candidate| candidate == line),
                "{line}\n{}",
                entry.contents
            );
        }
    }

    #[test]
    fn the_quake_and_ask_entries_launch_their_roles_and_stay_out_of_menus() {
        let data = Path::new("/home/dev/.local/share");
        for (role, id, name, subcommand) in [
            (WindowRole::Quake, "Quake", "Mimux Quake", "quake"),
            (WindowRole::Ask, "Ask", "Mimux Ask", "ask"),
        ] {
            let entry = role_entry(role, data);
            assert_eq!(
                entry.path(),
                data.join(format!(
                    "applications/io.github.mimux.Gui.{id}.p7681.desktop"
                ))
            );
            for line in [
                format!("Name={name}"),
                format!(
                    "Exec=env MIMUX_CONFIG=/home/dev/.config/mimux/config.toml /opt/mimux/bin/mimux-gui --port 7681 {subcommand}"
                ),
                format!("StartupWMClass=io.github.mimux.Gui.{id}.p7681"),
                format!(
                    "Icon=/home/dev/.local/share/icons/hicolor/scalable/apps/io.github.mimux.Mimux.{id}.svg"
                ),
                "NoDisplay=true".to_owned(),
            ] {
                assert!(
                    entry.contents.lines().any(|candidate| candidate == line),
                    "{line}\n{}",
                    entry.contents
                );
            }
        }
        assert!(!entry(data).contents.contains("NoDisplay"));
        for (role, subcommand) in [(WindowRole::Quake, "quake"), (WindowRole::Ask, "ask")] {
            let contents = role_entry(role, data).contents;
            assert!(
                contents.ends_with(&format!(
                    "Actions=background;\n\n[Desktop Action background]\nName=Start hidden\nExec=env MIMUX_CONFIG=/home/dev/.config/mimux/config.toml /opt/mimux/bin/mimux-gui --port 7681 {subcommand} --background\n"
                )),
                "the extension starts the window hidden through its action\n{contents}"
            );
        }
    }

    #[test]
    fn registration_keeps_an_existing_entry_until_refresh() {
        let data = tempfile::tempdir().unwrap();
        let entry = entry(data.path());
        fs::create_dir_all(entry.path().parent().unwrap()).unwrap();
        fs::write(entry.path(), "stale").unwrap();

        entry.register_if_missing().unwrap();
        assert_eq!(fs::read_to_string(entry.path()).unwrap(), "stale");

        entry.refresh().unwrap();
        assert_eq!(fs::read_to_string(entry.path()).unwrap(), entry.contents);
    }

    #[test]
    fn each_role_installs_its_own_logo() {
        let data = tempfile::tempdir().unwrap();
        let roles = [WindowRole::Main, WindowRole::Quake, WindowRole::Ask];
        for role in roles {
            role_entry(role, data.path()).refresh().unwrap();
        }
        let logos: Vec<_> = roles
            .iter()
            .map(|&role| fs::read(LauncherIcon::for_role(role).path(data.path())).unwrap())
            .collect();
        for (role, logo) in roles.iter().zip(&logos) {
            assert_eq!(logo.as_slice(), LauncherIcon::for_role(*role).svg);
        }
        assert!(
            logos[0] != logos[1] && logos[1] != logos[2] && logos[0] != logos[2],
            "the roles share a logo"
        );
    }
}
