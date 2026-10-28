//! The desktop's saved settings: the remembered profile and appearance choices, as JSON in the
//! port's directory, and the appearance choices again as the Ghostty configuration every window
//! of the port loads after the user's own.

use std::{
    fs, io,
    io::Write as _,
    path::{Path, PathBuf},
};

use anyhow::Context as _;
use mimux_application::ghostty::ports::DesktopSettings;
use mimux_models::{connections::ConfiguredServerPort, ghostty::Appearance};
use mimux_wire::ghostty::{SavedSettings, appearance_config_text};

use crate::port_directory;

const APPEARANCE_CONFIG_HEADER: &str =
    "# Managed by mimux-gui and `mimux ghostty settings`; loads after the Ghostty configuration.\n";

#[derive(Clone)]
pub struct DesktopSettingsFile {
    pub(super) path: PathBuf,
    pub(super) appearance_config: PathBuf,
    keep_profile: bool,
}

impl DesktopSettingsFile {
    #[must_use]
    pub fn new(configuration: &Path, port: ConfiguredServerPort) -> Self {
        Self {
            path: port_directory::path(configuration, port).join("desktop.json"),
            appearance_config: port_directory::appearance_config_path(configuration, port),
            keep_profile: false,
        }
    }
    pub(super) fn keep_profile(&mut self) {
        self.keep_profile = true;
    }

    pub(super) fn write_appearance_config(&self, appearance: &Appearance) -> anyhow::Result<()> {
        let contents = format!(
            "{APPEARANCE_CONFIG_HEADER}{}",
            appearance_config_text(appearance)
        );
        if fs::read(&self.appearance_config).is_ok_and(|current| current == contents.as_bytes()) {
            return Ok(());
        }
        replace_file(&self.appearance_config, contents.as_bytes())
    }
}

impl DesktopSettings for DesktopSettingsFile {
    fn load(&self) -> anyhow::Result<SavedSettings> {
        match fs::read(&self.path) {
            Ok(bytes) => serde_json::from_slice(&bytes)
                .with_context(|| format!("reading `{}`", self.path.display())),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(SavedSettings::default()),
            Err(error) => Err(error).with_context(|| format!("reading `{}`", self.path.display())),
        }
    }

    /// Replaces the file whole, so a crash leaves the previous settings or the new ones.
    fn save(&self, settings: &SavedSettings) -> anyhow::Result<()> {
        let _lock = super::appearance::shared::lock(self)?;
        let mut current = self.load()?;
        if !self.keep_profile {
            current.profile = settings.profile;
        }
        replace_file(&self.path, &serde_json::to_vec_pretty(&current)?)
    }

    /// Replaces the file whole, so a window watching it never loads half of it, and leaves it
    /// alone when the choices did not change, so no window reloads for nothing.
    fn write_config(&self, _appearance: &Appearance) -> anyhow::Result<()> {
        let _lock = super::appearance::shared::lock(self)?;
        let appearance = super::appearance::shared::effective(self)?;
        self.write_appearance_config(&appearance)
    }

    fn shader_file_size(&self, path: &Path) -> anyhow::Result<Option<u64>> {
        match fs::metadata(path) {
            Ok(metadata) => Ok(metadata.is_file().then_some(metadata.len())),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error).with_context(|| format!("inspecting `{}`", path.display())),
        }
    }
}

/// Writes a new file beside `path` and moves it over `path`.
pub(super) fn replace_file(path: &Path, contents: &[u8]) -> anyhow::Result<()> {
    let persist = || -> anyhow::Result<()> {
        let directory = path.parent().context("the file has no directory")?;
        fs::create_dir_all(directory)?;
        let mut temporary = tempfile::NamedTempFile::new_in(directory)?;
        temporary.write_all(contents)?;
        temporary.as_file().sync_all()?;
        temporary.persist(path)?;
        Ok(())
    };
    persist().with_context(|| format!("writing `{}`", path.display()))
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::MetadataExt as _;

    use mimux_models::ghostty::{FontSize, Theme};

    use super::*;

    #[test]
    fn the_appearance_config_holds_the_choices_and_is_replaced_whole_only_when_they_change() {
        let directory = tempfile::tempdir().unwrap();
        let settings = DesktopSettingsFile::new(
            &directory.path().join("config.toml"),
            ConfiguredServerPort::try_new(7681).unwrap(),
        );
        let config = directory.path().join("gui/7681/appearance.ghostty");
        let inode = || fs::metadata(&config).unwrap().ino();

        settings
            .write_appearance_config(&Appearance::default())
            .unwrap();
        assert_eq!(
            fs::read_to_string(&config).unwrap(),
            APPEARANCE_CONFIG_HEADER
        );
        let unchosen = inode();

        let chosen = Appearance {
            font_size: Some(FontSize::try_new(18).unwrap()),
            theme: Some(Theme::try_new("Invented Dusk".to_owned()).unwrap()),
            ..Appearance::default()
        };
        settings.write_appearance_config(&chosen).unwrap();
        assert_eq!(
            fs::read_to_string(&config).unwrap(),
            format!("{APPEARANCE_CONFIG_HEADER}font-size = 18\ntheme = Invented Dusk\n")
        );
        // Another file took the name, so a reader sees the old choices or the new ones whole.
        let replaced = inode();
        assert_ne!(replaced, unchosen);

        settings.write_appearance_config(&chosen).unwrap();
        assert_eq!(inode(), replaced);
        let names: Vec<_> = fs::read_dir(config.parent().unwrap())
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(names, ["appearance.ghostty"]);
    }
}
