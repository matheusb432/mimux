use std::{fs, io::Write as _, path::Path};

use anyhow::Context as _;
use mimux_wire::desktop_entry::{self, DesktopEntry};

use super::{control, settings::Settings};

/// Registers the port's desktop with the application launcher, replacing a changed entry. The
/// entry's file name matches the window's app id, so the shell shows the logo and can pin the
/// window.
pub fn install(port: u16, settings: &Settings, config: &Path) -> anyhow::Result<()> {
    let (path, entry) = entry(port, settings, config)?;
    write_if_changed(&path, entry.as_bytes())
}

/// Registers the entry only when it is absent. GNOME Shell keeps a mapped window bound to the
/// entry it loaded, and a rewrite while the window is open separates the window from its pinned
/// launcher, so a running desktop defers changes to `install` after its window closes.
pub fn install_if_missing(port: u16, settings: &Settings, config: &Path) -> anyhow::Result<()> {
    let (path, entry) = entry(port, settings, config)?;
    if path.exists() {
        return Ok(());
    }
    write_if_changed(&path, entry.as_bytes())
}

fn entry(
    port: u16,
    settings: &Settings,
    config: &Path,
) -> anyhow::Result<(std::path::PathBuf, String)> {
    let data = dirs::data_dir().context("the user data directory is unavailable")?;
    let icon = data.join(desktop_entry::ICON_PATH);
    write_if_changed(&icon, desktop_entry::ICON_SVG)?;
    let class = control::name(port);
    let config = std::path::absolute(config)?;
    let config = format!(
        "MIMUX_CONFIG={}",
        config
            .to_str()
            .context("the configuration path is not UTF-8")?
    );
    let executable = settings.executable.as_str();
    let port = port.to_string();
    let entry = DesktopEntry {
        name: "Mimux",
        comment: &format!("Terminal desktop for port {port}"),
        exec: &[
            "env", &config, executable, "--port", &port, "ghostty", "open",
        ],
        try_exec: executable,
        icon: icon.to_str().context("the icon path is not UTF-8")?,
        window_class: &class,
        hidden: false,
    };
    Ok((data.join(entry.path()), entry.encode()))
}

fn write_if_changed(path: &Path, contents: &[u8]) -> anyhow::Result<()> {
    if fs::read(path).is_ok_and(|existing| existing == contents) {
        return Ok(());
    }
    let directory = path.parent().context("desktop file has no parent")?;
    fs::create_dir_all(directory)?;
    let mut temporary = tempfile::NamedTempFile::new_in(directory)?;
    temporary.write_all(contents)?;
    temporary.as_file().sync_all()?;
    temporary
        .persist(path)
        .with_context(|| format!("writing `{}`", path.display()))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writing_creates_directories_and_replaces_changed_contents() -> anyhow::Result<()> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("applications/entry.desktop");
        write_if_changed(&path, b"first")?;
        write_if_changed(&path, b"second")?;
        assert_eq!(fs::read(&path)?, b"second");
        assert_eq!(fs::read_dir(path.parent().context("parent")?)?.count(), 1);
        Ok(())
    }
}
