//! The desktop's saved settings: the remembered profile and appearance choices, as JSON in the
//! port's directory.

use std::{
    fs, io,
    io::Write as _,
    path::{Path, PathBuf},
};

use anyhow::Context as _;
use mimux_application::ghostty::ports::DesktopSettings;
use mimux_models::{connections::ConfiguredServerPort, ghostty::Appearance};
use mimux_wire::ghostty::SavedSettings;

use crate::port_directory;

pub struct DesktopSettingsFile {
    path: PathBuf,
}

impl DesktopSettingsFile {
    #[must_use]
    pub fn new(configuration: &Path, port: ConfiguredServerPort) -> Self {
        Self {
            path: port_directory::path(configuration, port).join("desktop.json"),
        }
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
        let persist = || -> anyhow::Result<()> {
            let directory = self
                .path
                .parent()
                .context("the settings have no directory")?;
            fs::create_dir_all(directory)?;
            let mut temporary = tempfile::NamedTempFile::new_in(directory)?;
            temporary.write_all(&serde_json::to_vec_pretty(settings)?)?;
            temporary.as_file().sync_all()?;
            temporary.persist(&self.path)?;
            Ok(())
        };
        persist().with_context(|| format!("writing `{}`", self.path.display()))
    }

    /// Only the Ghostty renderer reads a generated configuration; the window has none to write.
    fn write_config(&self, _appearance: &Appearance) -> anyhow::Result<()> {
        Ok(())
    }

    fn shader_file_size(&self, path: &Path) -> anyhow::Result<Option<u64>> {
        match fs::metadata(path) {
            Ok(metadata) => Ok(metadata.is_file().then_some(metadata.len())),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error).with_context(|| format!("inspecting `{}`", path.display())),
        }
    }
}
