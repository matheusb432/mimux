//! The desktop's saved settings: the remembered profile and appearance choices, as JSON in the
//! port's directory, and the appearance choices again as one Ghostty configuration for each
//! window of the port, which it loads after the user's own.

use std::{
    fs, io,
    path::{Path, PathBuf},
};

use anyhow::Context as _;
use mimux_application::ghostty::ports::DesktopSettings;
use mimux_models::{
    connections::ConfiguredServerPort,
    ghostty::{Appearance, DesktopWindow},
};
use mimux_wire::ghostty::{SavedSettings, appearance_config_text};
use tokio::runtime::RuntimeFlavor;

use crate::{atomic_write, port_directory, port_state_file::PortStateFile};

const APPEARANCE_CONFIG_HEADER: &str =
    "# Managed by mimux-gui and `mimux ghostty settings`; loads after the Ghostty configuration.\n";

#[derive(Clone)]
pub struct DesktopSettingsFile {
    file: PortStateFile<SavedSettings>,
    keep_profile: bool,
}

impl DesktopSettingsFile {
    #[must_use]
    pub fn new(configuration: &Path, port: ConfiguredServerPort) -> Self {
        Self {
            file: PortStateFile::new(configuration, port, "desktop.json"),
            keep_profile: false,
        }
    }
    pub(super) fn keep_profile(&mut self) {
        self.keep_profile = true;
    }

    pub(super) fn path(&self) -> &Path {
        self.file.path()
    }

    /// The generated configuration `window` loads, beside the settings.
    pub(super) fn appearance_config(&self, window: DesktopWindow) -> PathBuf {
        self.path()
            .with_file_name(port_directory::appearance_config_name(window))
    }

    /// Saves what `change` makes of the saved settings, leaving the file alone when that is what
    /// it holds; the caller holds the [appearance lock](super::appearance::shared::lock).
    pub(super) fn update(&self, change: impl FnOnce(&mut SavedSettings)) -> anyhow::Result<()> {
        let mut settings = self.file.load_or_default()?;
        change(&mut settings);
        self.file.save(&settings)
    }

    /// Runs `work` on this thread holding the [appearance lock](super::appearance::shared::lock),
    /// which can take a bounded wait. On a multi-thread runtime's worker, the runtime first hands
    /// the worker's other tasks to another thread, so they keep running while `work` waits and
    /// syncs files: the port's synchronous calls cannot yield instead. Elsewhere, including on a
    /// current-thread runtime, which has no thread to hand them to, `work` runs as a plain call.
    fn with_appearance_lock<T>(
        &self,
        work: impl FnOnce() -> anyhow::Result<T>,
    ) -> anyhow::Result<T> {
        let locked = || {
            let _lock = super::appearance::shared::lock(self)?;
            work()
        };
        match tokio::runtime::Handle::try_current() {
            Ok(runtime) if runtime.runtime_flavor() == RuntimeFlavor::MultiThread => {
                tokio::task::block_in_place(locked)
            }
            _ => locked(),
        }
    }

    /// Writes each window's generated configuration.
    pub(super) fn write_appearance_configs(&self, appearance: &Appearance) -> anyhow::Result<()> {
        for window in DesktopWindow::ALL {
            self.write_appearance_config(appearance, window)?;
        }
        Ok(())
    }

    fn write_appearance_config(
        &self,
        appearance: &Appearance,
        window: DesktopWindow,
    ) -> anyhow::Result<()> {
        let path = self.appearance_config(window);
        let contents = format!(
            "{APPEARANCE_CONFIG_HEADER}{}",
            appearance_config_text(appearance, window)
        );
        atomic_write::write_if_changed(&path, contents.as_bytes())
            .with_context(|| format!("writing `{}`", path.display()))
    }
}

impl DesktopSettings for DesktopSettingsFile {
    fn load(&self) -> anyhow::Result<SavedSettings> {
        self.file.load_or_default()
    }

    /// Saves the profile, unless the window keeps the one on file, and keeps the saved
    /// appearance; replaces the file whole, so a crash leaves the previous settings or the new
    /// ones.
    fn save(&self, settings: &SavedSettings) -> anyhow::Result<()> {
        let remember = |current: &mut SavedSettings| {
            if !self.keep_profile {
                current.profile = settings.profile;
            }
        };
        self.with_appearance_lock(|| self.update(remember))
    }

    /// Replaces the file whole, so a window watching it never loads half of it, and leaves it
    /// alone when the choices did not change, so no window reloads for nothing.
    fn write_config(&self, _appearance: &Appearance) -> anyhow::Result<()> {
        self.with_appearance_lock(|| {
            let appearance = super::appearance::shared::effective(self)?;
            self.write_appearance_configs(&appearance)
        })
    }

    fn shader_file_size(&self, path: &Path) -> anyhow::Result<Option<u64>> {
        match fs::metadata(path) {
            Ok(metadata) => Ok(metadata.is_file().then_some(metadata.len())),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error).with_context(|| format!("inspecting `{}`", path.display())),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::MetadataExt as _;

    use mimux_models::ghostty::{FontSize, ShaderStack, Theme, WindowAppearance};

    use super::*;

    fn settings_in(directory: &Path) -> DesktopSettingsFile {
        DesktopSettingsFile::new(
            &directory.join("config.toml"),
            ConfiguredServerPort::try_new(7681).unwrap(),
        )
    }

    fn profile(id: i64) -> SavedSettings {
        SavedSettings {
            profile: Some(id),
            ..SavedSettings::default()
        }
    }

    #[test]
    fn each_windows_config_holds_the_shared_choices_and_its_shaders_replaced_whole_on_change() {
        let directory = tempfile::tempdir().unwrap();
        let settings = settings_in(directory.path());
        let config = |name: &str| directory.path().join("gui/7681").join(name);
        let inode = |name: &str| fs::metadata(config(name)).unwrap().ino();

        settings
            .write_appearance_configs(&Appearance::default())
            .unwrap();
        for name in [
            "appearance-main.ghostty",
            "appearance-quake.ghostty",
            "appearance-ask.ghostty",
        ] {
            assert_eq!(
                fs::read_to_string(config(name)).unwrap(),
                APPEARANCE_CONFIG_HEADER
            );
        }
        let unchosen = inode("appearance-quake.ghostty");

        let mut chosen = Appearance::uniform(WindowAppearance {
            font_size: Some(FontSize::try_new(18).unwrap()),
            theme: Some(Theme::try_new("Invented Dusk".to_owned()).unwrap()),
            ..WindowAppearance::default()
        });
        chosen.quake.font_size = Some(FontSize::try_new(11).unwrap());
        chosen.quake.shaders = Some(ShaderStack::default());
        settings.write_appearance_configs(&chosen).unwrap();
        for name in ["appearance-main.ghostty", "appearance-ask.ghostty"] {
            assert_eq!(
                fs::read_to_string(config(name)).unwrap(),
                format!("{APPEARANCE_CONFIG_HEADER}font-size = 18\ntheme = Invented Dusk\n")
            );
        }
        assert_eq!(
            fs::read_to_string(config("appearance-quake.ghostty")).unwrap(),
            format!(
                "{APPEARANCE_CONFIG_HEADER}font-size = 11\ntheme = Invented Dusk\ncustom-shader =\n"
            )
        );
        // Another file took the name, so a reader sees the old choices or the new ones whole.
        let replaced = inode("appearance-quake.ghostty");
        assert_ne!(replaced, unchosen);

        settings.write_appearance_configs(&chosen).unwrap();
        assert_eq!(inode("appearance-quake.ghostty"), replaced);
        let mut names: Vec<_> = fs::read_dir(config(""))
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        names.sort();
        assert_eq!(
            names,
            [
                "appearance-ask.ghostty",
                "appearance-main.ghostty",
                "appearance-quake.ghostty"
            ]
        );
    }

    #[test]
    fn a_save_waiting_for_the_lock_leaves_its_runtime_worker_to_other_tasks() {
        let directory = tempfile::tempdir().unwrap();
        let settings = settings_in(directory.path());
        let held = super::super::appearance::shared::lock(&settings).unwrap();
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .build()
            .unwrap();
        runtime.block_on(async {
            let (saving, save_started) = tokio::sync::oneshot::channel();
            let saver = settings.clone();
            let save = tokio::spawn(async move {
                saving.send(()).unwrap();
                saver.save(&profile(2))
            });
            save_started.await.unwrap();
            // Had the save kept the only worker, this task would wait until it gave up on the lock.
            tokio::spawn(async {}).await.unwrap();
            assert!(!save.is_finished());
            drop(held);
            save.await.unwrap().unwrap();
        });
        assert_eq!(settings.load().unwrap().profile, Some(2));
    }

    #[tokio::test]
    async fn a_current_thread_runtime_saves_and_writes_the_configs_on_its_thread() {
        let directory = tempfile::tempdir().unwrap();
        let settings = settings_in(directory.path());
        settings.save(&profile(2)).unwrap();
        settings.write_config(&Appearance::default()).unwrap();
        assert_eq!(settings.load().unwrap().profile, Some(2));
        assert!(settings.appearance_config(DesktopWindow::Main).is_file());
    }
}
