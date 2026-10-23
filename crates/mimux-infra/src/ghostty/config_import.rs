use std::{
    fs, io,
    path::{Path, PathBuf},
};

use anyhow::{Context as _, ensure};
use mimux_wire::ghostty::config::DEFAULT_FILE_NAMES;

use super::settings::Settings;

const MARKER: &str = ".mimux-import";
const DEPTH_MAX: usize = 8;
const ENTRIES_MAX: usize = 2048;
const BYTES_MAX: u64 = 64 * 1024 * 1024;

/// A Ghostty configuration directory holding at least one of Ghostty's default files.
pub struct GhosttyConfigDirectory(PathBuf);

impl GhosttyConfigDirectory {
    /// Returns `None` when the directory holds neither default configuration file.
    pub fn locate(path: PathBuf) -> io::Result<Option<Self>> {
        for name in DEFAULT_FILE_NAMES {
            match fs::metadata(path.join(name)) {
                Ok(metadata) if metadata.is_file() => return Ok(Some(Self(path))),
                Ok(_) => {}
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(error),
            }
        }
        Ok(None)
    }

    #[must_use]
    pub fn as_path(&self) -> &Path {
        &self.0
    }
}

/// Ghostty's own configuration directory for this user.
#[must_use]
pub fn default_source() -> Option<PathBuf> {
    dirs::config_dir().map(|directory| directory.join("ghostty"))
}

#[must_use]
pub fn has_import(settings: &Settings) -> bool {
    imported_directory(settings).join(MARKER).is_file()
}

/// Copies the directory as the renderer's default configuration, replacing any earlier copy.
/// Relative includes, shaders, and themes keep resolving inside the copy.
pub fn import(source: &GhosttyConfigDirectory, settings: &Settings) -> anyhow::Result<()> {
    let home = settings.xdg_config_directory();
    fs::create_dir_all(&home)?;
    let staging = tempfile::tempdir_in(&home)?;
    let staged = staging.path().join("ghostty");
    copy_tree(&source.0, &staged, 0, &mut CopyBudget::default())?;
    fs::write(staged.join(MARKER), source.0.as_os_str().as_encoded_bytes())?;
    let destination = imported_directory(settings);
    if destination.exists() {
        rustix::fs::renameat_with(
            rustix::fs::CWD,
            &staged,
            rustix::fs::CWD,
            &destination,
            rustix::fs::RenameFlags::EXCHANGE,
        )?;
    } else {
        fs::rename(&staged, &destination)?;
    }
    Ok(())
}

fn imported_directory(settings: &Settings) -> PathBuf {
    settings.xdg_config_directory().join("ghostty")
}

#[derive(Default)]
struct CopyBudget {
    entries: usize,
    bytes: u64,
}

fn copy_tree(
    source: &Path,
    destination: &Path,
    depth: usize,
    budget: &mut CopyBudget,
) -> anyhow::Result<()> {
    ensure!(
        depth <= DEPTH_MAX,
        "Ghostty configuration nests more than {DEPTH_MAX} directories at `{}`",
        source.display()
    );
    fs::create_dir(destination)?;
    for entry in fs::read_dir(source).with_context(|| format!("reading `{}`", source.display()))? {
        let entry = entry?;
        budget.entries += 1;
        ensure!(
            budget.entries <= ENTRIES_MAX,
            "Ghostty configuration has more than {ENTRIES_MAX} entries"
        );
        let path = entry.path();
        let metadata = match fs::metadata(&path) {
            Ok(metadata) => metadata,
            // A dangling link cannot affect Ghostty, which also fails to open it.
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error.into()),
        };
        let target = destination.join(entry.file_name());
        if metadata.is_dir() {
            copy_tree(&path, &target, depth + 1, budget)?;
        } else if metadata.is_file() {
            budget.bytes += metadata.len();
            ensure!(
                budget.bytes <= BYTES_MAX,
                "Ghostty configuration is larger than {} MiB",
                BYTES_MAX / 1024 / 1024
            );
            fs::copy(&path, &target).with_context(|| format!("copying `{}`", path.display()))?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(path: &Path, contents: &str) -> anyhow::Result<()> {
        fs::create_dir_all(path.parent().context("file has no parent")?)?;
        fs::write(path, contents)?;
        Ok(())
    }

    #[test]
    fn locating_requires_a_default_configuration_file() -> anyhow::Result<()> {
        let root = tempfile::tempdir()?;
        assert!(GhosttyConfigDirectory::locate(root.path().join("missing"))?.is_none());
        write(&root.path().join("themes/dusk"), "background = #000000")?;
        assert!(GhosttyConfigDirectory::locate(root.path().to_owned())?.is_none());
        for name in DEFAULT_FILE_NAMES {
            let source = root.path().join(name.replace('.', "-"));
            write(&source.join(name), "font-size = 13")?;
            assert!(GhosttyConfigDirectory::locate(source)?.is_some(), "{name}");
        }
        Ok(())
    }

    #[test]
    fn import_copies_the_tree_and_replaces_an_earlier_copy() -> anyhow::Result<()> {
        let root = tempfile::tempdir()?;
        let settings = Settings::new(&root.path().join("mimux/config.toml"), 3000)?;
        assert!(!has_import(&settings));
        let source = root.path().join("ghostty");
        write(
            &source.join("config.ghostty"),
            "config-file = ?extra.ghostty",
        )?;
        write(
            &source.join("extra.ghostty"),
            "custom-shader = shaders/glow.glsl",
        )?;
        write(&source.join("shaders/glow.glsl"), "void main() {}")?;
        std::os::unix::fs::symlink(root.path().join("absent"), source.join("dangling"))?;
        let template = settings
            .xdg_config_directory()
            .join("ghostty/config.ghostty");
        write(&template, "# template")?;

        let located = GhosttyConfigDirectory::locate(source.clone())?.context("source")?;
        import(&located, &settings)?;
        let imported = settings.xdg_config_directory().join("ghostty");
        assert!(has_import(&settings));
        assert_eq!(
            fs::read_to_string(imported.join("config.ghostty"))?,
            "config-file = ?extra.ghostty"
        );
        assert_eq!(
            fs::read_to_string(imported.join("shaders/glow.glsl"))?,
            "void main() {}"
        );
        assert!(!imported.join("dangling").exists());

        fs::remove_file(source.join("extra.ghostty"))?;
        write(&source.join("config.ghostty"), "font-size = 15")?;
        import(&located, &settings)?;
        assert_eq!(
            fs::read_to_string(imported.join("config.ghostty"))?,
            "font-size = 15"
        );
        assert!(!imported.join("extra.ghostty").exists());
        assert_eq!(fs::read_dir(settings.xdg_config_directory())?.count(), 1);
        Ok(())
    }

    #[test]
    fn oversized_import_leaves_the_earlier_copy_in_place() -> anyhow::Result<()> {
        let root = tempfile::tempdir()?;
        let settings = Settings::new(&root.path().join("mimux/config.toml"), 3000)?;
        let source = root.path().join("ghostty");
        write(&source.join("config"), "font-size = 13")?;
        let located = GhosttyConfigDirectory::locate(source.clone())?.context("source")?;
        import(&located, &settings)?;
        for index in 0..ENTRIES_MAX {
            write(&source.join(format!("themes/{index}")), "")?;
        }
        assert!(import(&located, &settings).is_err());
        let imported = settings.xdg_config_directory().join("ghostty");
        assert_eq!(
            fs::read_to_string(imported.join("config"))?,
            "font-size = 13"
        );
        assert!(!imported.join("themes").exists());
        assert_eq!(fs::read_dir(settings.xdg_config_directory())?.count(), 1);
        Ok(())
    }
}
