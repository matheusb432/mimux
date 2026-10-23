use std::{
    fs,
    io::{self, Write as _},
    path::{Path, PathBuf},
};

use anyhow::Context as _;
use mimux_models::connections::ConfiguredServerPort;
use mimux_wire::desktop_entry::{self, DesktopEntry};

use crate::window_role::{ApplicationId, WindowRole};

/// The launcher entry for one role on one port, ready to write beneath the user data directory.
pub(crate) struct LauncherEntry {
    path: PathBuf,
    contents: String,
    icon: PathBuf,
}

impl LauncherEntry {
    /// The entry runs `executable` with the same configuration and port, so a launcher click, or
    /// for the quake window its GNOME extension, raises or starts this role's window. The quake's
    /// entry stays out of application menus: only the extension launches it, since it places the
    /// window.
    pub(crate) fn new(
        role: WindowRole,
        id: &ApplicationId,
        port: ConfiguredServerPort,
        executable: &Path,
        configuration: &Path,
        data: &Path,
    ) -> anyhow::Result<Self> {
        let icon = data.join(desktop_entry::ICON_PATH);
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
        let entry = DesktopEntry {
            name: role.launcher_name(),
            comment: &match role {
                WindowRole::Main => format!("Native terminal for the Mimux server on port {port}"),
                WindowRole::Quake => {
                    format!("Drop-down terminal for the Mimux server on port {port}")
                }
            },
            exec: &exec,
            try_exec: &executable,
            icon: &utf8(&icon, "icon")?,
            window_class: id.as_str(),
            hidden: role == WindowRole::Quake,
        };
        Ok(Self {
            path: data.join(entry.path()),
            contents: entry.encode(),
            icon,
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
        write_if_changed(&self.icon, desktop_entry::ICON_SVG)?;
        write_if_changed(&self.path, self.contents.as_bytes())
    }
}

fn write_if_changed(path: &Path, contents: &[u8]) -> io::Result<()> {
    if fs::read(path).is_ok_and(|existing| existing == contents) {
        return Ok(());
    }
    let directory = path
        .parent()
        .ok_or_else(|| io::Error::other(format!("`{}` has no parent", path.display())))?;
    fs::create_dir_all(directory)?;
    let mut temporary = tempfile::NamedTempFile::new_in(directory)?;
    temporary.write_all(contents)?;
    temporary.as_file().sync_all()?;
    temporary.persist(path).map_err(|error| error.error)?;
    Ok(())
}

#[cfg(test)]
mod tests {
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
    fn the_quake_entry_launches_its_role_and_stays_out_of_menus() {
        let data = Path::new("/home/dev/.local/share");
        let quake = role_entry(WindowRole::Quake, data);
        assert_eq!(
            quake.path(),
            data.join("applications/io.github.mimux.Gui.Quake.p7681.desktop")
        );
        for line in [
            "Name=Mimux Quake",
            "Exec=env MIMUX_CONFIG=/home/dev/.config/mimux/config.toml /opt/mimux/bin/mimux-gui --port 7681 quake",
            "StartupWMClass=io.github.mimux.Gui.Quake.p7681",
            "NoDisplay=true",
        ] {
            assert!(
                quake.contents.lines().any(|candidate| candidate == line),
                "{line}\n{}",
                quake.contents
            );
        }
        assert!(!entry(data).contents.contains("NoDisplay"));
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
        assert_eq!(
            fs::read(data.path().join(desktop_entry::ICON_PATH)).unwrap(),
            desktop_entry::ICON_SVG
        );
    }
}
