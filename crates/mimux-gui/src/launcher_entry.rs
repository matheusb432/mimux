use std::{
    fs, io,
    path::{Path, PathBuf},
};

use anyhow::Context as _;
use mimux_gui::atomic_write::write_if_changed;
use mimux_models::connections::ConfiguredServerPort;
use mimux_wire::desktop_entry::{DesktopAction, DesktopEntry};

use crate::window_role::{ApplicationId, WindowKind, WindowRole};

/// The quake and git entries' action that starts their window in the background; the GNOME Shell
/// extension runs the quake's to start it hidden.
pub(crate) const BACKGROUND_ACTION: &str = "background";

/// One role's logo, which the role's entries name by its absolute path.
#[derive(Clone, Copy, Debug)]
struct LauncherIcon {
    file_stem: &'static str,
    svg: &'static [u8],
}

impl LauncherIcon {
    /// Directory of the logos relative to the user data directory.
    const DIRECTORY: &str = "icons/hicolor/scalable/apps";

    const fn for_role(kind: WindowKind) -> Self {
        match kind {
            WindowKind::Git => Self {
                file_stem: "io.github.mimux.Mimux.Git",
                svg: include_bytes!("launcher_entry/git.svg"),
            },
            WindowKind::Terminal(role) => Self::for_terminal(role),
        }
    }

    const fn for_terminal(role: WindowRole) -> Self {
        match role {
            WindowRole::Main => Self {
                file_stem: "io.github.mimux.Mimux",
                svg: include_bytes!("launcher_entry/main.svg"),
            },
            WindowRole::Quake => Self {
                file_stem: "io.github.mimux.Mimux.Quake",
                svg: include_bytes!("launcher_entry/quake.svg"),
            },
            WindowRole::Ask => Self {
                file_stem: "io.github.mimux.Mimux.Ask",
                svg: include_bytes!("launcher_entry/ask.svg"),
            },
        }
    }

    /// The name carries a hash of the logo because GNOME Shell keeps showing the logo it first
    /// loaded from a path until it restarts, so a changed logo needs a new path.
    fn file_name(self) -> String {
        format!("{}-{:08x}.svg", self.file_stem, fnv1a_32(self.svg))
    }

    fn path(self, data: &Path) -> PathBuf {
        data.join(Self::DIRECTORY).join(self.file_name())
    }

    /// Whether `file_name` is a logo this role installed, unhashed or under another hash.
    fn is_previous(self, file_name: &str) -> bool {
        if file_name == self.file_name() {
            return false;
        }
        file_name
            .strip_prefix(self.file_stem)
            .and_then(|rest| rest.strip_suffix(".svg"))
            .is_some_and(|hash| hash.is_empty() || hash.starts_with('-'))
    }
}

fn fnv1a_32(bytes: &[u8]) -> u32 {
    bytes.iter().fold(0x811c_9dc5, |hash, &byte| {
        (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193)
    })
}

/// The launcher entry for one role on one port, ready to write beneath the user data directory.
pub(crate) struct LauncherEntry {
    path: PathBuf,
    contents: String,
    icon: PathBuf,
    launcher_icon: LauncherIcon,
}

impl LauncherEntry {
    /// The entry runs `executable` with the same configuration and port, so a launcher click, or
    /// for the quake window the GNOME extension, raises or starts this role's window. Only
    /// the session window's entry shows in application menus: the extension launches the quake,
    /// since it places the window, and a keybinding toggles the Ask window.
    pub(crate) fn new(
        kind: impl Into<WindowKind>,
        id: &ApplicationId,
        port: ConfiguredServerPort,
        executable: &Path,
        configuration: &Path,
        data: &Path,
    ) -> anyhow::Result<Self> {
        let kind = kind.into();
        let launcher_icon = LauncherIcon::for_role(kind);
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
        exec.extend(kind.subcommand());
        let background_exec: Vec<&str> = exec.iter().copied().chain(["--background"]).collect();
        let background = [DesktopAction {
            id: BACKGROUND_ACTION,
            name: "Start hidden",
            exec: &background_exec,
        }];
        let entry = DesktopEntry {
            name: kind.launcher_name(),
            comment: &match kind {
                WindowKind::Terminal(WindowRole::Main) => {
                    format!("Native terminal for the Mimux server on port {port}")
                }
                WindowKind::Terminal(WindowRole::Quake) => {
                    format!("Drop-down terminal for the Mimux server on port {port}")
                }
                WindowKind::Terminal(WindowRole::Ask) => {
                    format!("Claude Code conversations for the Mimux server on port {port}")
                }
                WindowKind::Git => {
                    format!("Git projects and diffs for the Mimux server on port {port}")
                }
            },
            exec: &exec,
            try_exec: &executable,
            icon: &utf8(&icon, "icon")?,
            window_class: id.as_str(),
            hidden: matches!(
                kind,
                WindowKind::Terminal(WindowRole::Quake | WindowRole::Ask)
            ),
            actions: match kind {
                WindowKind::Terminal(WindowRole::Quake) | WindowKind::Git => &background,
                WindowKind::Terminal(WindowRole::Main | WindowRole::Ask) => &[],
            },
        };
        Ok(Self {
            path: data.join(entry.path()),
            contents: entry.encode(),
            icon,
            launcher_icon,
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

    /// Rewrites a changed entry and removes the role's previous logos. Call it only once the
    /// window is closed: GNOME Shell keeps an open window bound to the entry it loaded, and a
    /// rewrite would separate the window from its pinned launcher.
    pub(crate) fn refresh(&self) -> io::Result<()> {
        write_if_changed(&self.icon, self.launcher_icon.svg)?;
        write_if_changed(&self.path, self.contents.as_bytes())?;
        self.remove_previous_icons()
    }

    fn remove_previous_icons(&self) -> io::Result<()> {
        let Some(directory) = self.icon.parent() else {
            return Ok(());
        };
        for item in fs::read_dir(directory)? {
            let item = item?;
            let previous = item
                .file_name()
                .to_str()
                .is_some_and(|name| self.launcher_icon.is_previous(name));
            if previous {
                remove_if_present(&item.path())?;
            }
        }
        Ok(())
    }
}

fn remove_if_present(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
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
        kind_entry(role.into(), data)
    }

    fn kind_entry(kind: WindowKind, data: &Path) -> LauncherEntry {
        let port = ConfiguredServerPort::try_new(7681).unwrap();
        LauncherEntry::new(
            kind,
            &ApplicationId::new(kind, port),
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
            &format!(
                "Icon=/home/dev/.local/share/icons/hicolor/scalable/apps/{}",
                LauncherIcon::for_role(WindowRole::Main.into()).file_name()
            ),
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
                    "Icon=/home/dev/.local/share/icons/hicolor/scalable/apps/{}",
                    LauncherIcon::for_role(role.into()).file_name()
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
        let git = kind_entry(WindowKind::Git, data).contents;
        assert!(
            !git.contains("NoDisplay"),
            "the git window shows in menus\n{git}"
        );
        assert!(
            git.lines().any(|line| line
                == "Exec=env MIMUX_CONFIG=/home/dev/.config/mimux/config.toml /opt/mimux/bin/mimux-gui --port 7681 git"),
            "{git}"
        );
        let quake = role_entry(WindowRole::Quake, data).contents;
        assert!(
            quake.ends_with(
                "Actions=background;\n\n[Desktop Action background]\nName=Start hidden\nExec=env MIMUX_CONFIG=/home/dev/.config/mimux/config.toml /opt/mimux/bin/mimux-gui --port 7681 quake --background\n"
            ),
            "the extension starts the quake hidden through its action\n{quake}"
        );
        let ask = role_entry(WindowRole::Ask, data).contents;
        assert!(
            !ask.contains("Actions="),
            "the extension finds no action that starts the Ask window\n{ask}"
        );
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
    fn a_changed_logo_gets_a_new_path_and_replaces_the_roles_previous_ones() {
        let main = LauncherIcon::for_role(WindowRole::Main.into());
        let changed = LauncherIcon {
            svg: b"<svg/>",
            ..main
        };
        assert_ne!(main.file_name(), changed.file_name());

        let data = tempfile::tempdir().unwrap();
        let directory = data.path().join(LauncherIcon::DIRECTORY);
        fs::create_dir_all(&directory).unwrap();
        let quake = role_entry(WindowRole::Quake, data.path());
        quake.refresh().unwrap();
        for previous in ["io.github.mimux.Mimux.svg", &changed.file_name()] {
            fs::write(directory.join(previous), "old").unwrap();
        }

        entry(data.path()).refresh().unwrap();

        let mut installed: Vec<_> = fs::read_dir(&directory)
            .unwrap()
            .map(|item| item.unwrap().file_name().into_string().unwrap())
            .collect();
        installed.sort();
        assert_eq!(
            installed,
            [main.file_name(), quake.launcher_icon.file_name()]
        );
    }

    #[test]
    fn each_role_installs_its_own_logo() {
        let data = tempfile::tempdir().unwrap();
        let kinds = [
            WindowRole::Main.into(),
            WindowRole::Quake.into(),
            WindowRole::Ask.into(),
            WindowKind::Git,
        ];
        for kind in kinds {
            kind_entry(kind, data.path()).refresh().unwrap();
        }
        let logos: Vec<_> = kinds
            .iter()
            .map(|&kind| fs::read(LauncherIcon::for_role(kind).path(data.path())).unwrap())
            .collect();
        for (kind, logo) in kinds.iter().zip(&logos) {
            assert_eq!(logo.as_slice(), LauncherIcon::for_role(*kind).svg);
        }
        for (index, logo) in logos.iter().enumerate() {
            assert!(
                logos[index + 1..].iter().all(|other| other != logo),
                "the windows share a logo"
            );
        }
    }
}
