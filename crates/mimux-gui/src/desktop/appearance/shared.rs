//! Port-scoped appearance transactions shared by the main and quake processes. The lock covers
//! only local files and appearance interactors with a no-op renderer; RPCs run outside it. Both
//! windows watch the generated configuration, so replacing it reloads every live surface.
//!
//! A preview lasts while both its owner, whose process id names it, and the process that applied
//! it run: a settings picker that stops without reverting, or a window that stops, leaves a
//! preview that the next transaction in any process drops. Each task runs one when
//! [the shared files change](super::change_watch) and once [`preview_ended`] finds a preview's
//! processes gone, which it asks only while a preview shows.

use std::{
    fs::{self, File, OpenOptions},
    path::{Path, PathBuf},
    time::Duration,
};

use anyhow::Context as _;
use mimux_application::ghostty::{
    Desktop,
    ports::{DesktopRenderer, DesktopSettings, NativeTab, NativeTabUpdate},
    preview_desktop_appearance::{self, PreviewDesktopAppearance},
    revert_desktop_appearance, save_desktop_appearance,
};
use mimux_models::ghostty::{Appearance, PreviewOwner};
use mimux_wire::ghostty::SavedSettings;
use serde_json::{Value, json};

use super::super::settings::{DesktopSettingsFile, replace_file};

pub(in crate::desktop) enum Change {
    Read,
    Preview {
        appearance: Appearance,
        owner: PreviewOwner,
    },
    Save {
        appearance: Option<Appearance>,
        owner: PreviewOwner,
    },
    Revert(PreviewOwner),
    ReleaseProcess,
}

#[derive(Clone)]
struct Preview {
    appearance: Appearance,
    owner: PreviewOwner,
    /// When the owner's process started, so a process that later reuses its id does not own the
    /// preview; `None` in a file from an earlier version, whose previews no longer apply.
    owner_start: Option<String>,
    /// The process that applied the preview.
    process: u32,
    process_start: String,
}

/// A bounded wait rather than a blocking flock on another process that stopped mid-transaction.
pub(crate) fn lock(settings: &DesktopSettingsFile) -> anyhow::Result<File> {
    let directory = settings
        .path
        .parent()
        .context("settings have no directory")?;
    fs::create_dir_all(directory)?;
    let file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(directory.join("appearance.lock"))?;
    for _ in 0..100 {
        match file.try_lock() {
            Ok(()) => return Ok(file),
            Err(std::fs::TryLockError::WouldBlock) => std::thread::sleep(Duration::from_millis(5)),
            Err(std::fs::TryLockError::Error(error)) => return Err(error.into()),
        }
    }
    anyhow::bail!("appearance is busy; try again")
}

fn preview_path(settings: &DesktopSettingsFile) -> PathBuf {
    settings.path.with_file_name("appearance-preview.json")
}

/// The files whose changes a transaction should follow; their directory exists on return.
pub(in crate::desktop) fn watched_files(
    settings: &DesktopSettingsFile,
) -> anyhow::Result<Vec<PathBuf>> {
    if let Some(directory) = settings.path.parent() {
        fs::create_dir_all(directory)?;
    }
    Ok(vec![
        settings.path.clone(),
        preview_path(settings),
        settings.appearance_config.clone(),
    ])
}

/// Whether the preview on file outlived its owner or the process that applied it, without taking
/// the lock or reading the saved settings; a later transaction repairs it.
pub(in crate::desktop) fn preview_ended(settings: &DesktopSettingsFile) -> bool {
    read_preview(settings).is_ok_and(|preview| preview.is_some_and(|preview| !preview.alive()))
}

/// The caller holds the settings lock, including startup and profile persistence.
pub(crate) fn effective(settings: &DesktopSettingsFile) -> anyhow::Result<Appearance> {
    Ok(match read_preview(settings)?.filter(Preview::alive) {
        Some(preview) => preview.appearance,
        None => settings.load()?.appearance,
    })
}

/// Runs existing appearance rules against the latest shared snapshot. No renderer call here
/// reaches another thread or process; configuration file watchers provide the reload.
pub(in crate::desktop) async fn execute(
    desktop: &mut Desktop,
    settings: &DesktopSettingsFile,
    change: Change,
) -> anyhow::Result<()> {
    let _lock = lock(settings)?;
    let saved = settings.load()?;
    let previous = read_preview(settings)?.filter(Preview::alive);
    let preview = previous.as_ref().map(|preview| PreviewDesktopAppearance {
        appearance: preview.appearance.clone(),
        owner: preview.owner,
    });
    desktop.synchronize_appearance(saved.appearance, preview);
    let transaction = Transaction(settings.clone());
    let mut process = previous
        .as_ref()
        .map_or(std::process::id(), |preview| preview.process);
    let result = match change {
        Change::Read => Ok(()),
        Change::Preview { appearance, owner } => {
            let result = preview_desktop_appearance::execute(
                PreviewDesktopAppearance { appearance, owner },
                desktop,
                &ReloadFromFile,
                &transaction,
            )
            .await;
            if result.is_ok() {
                process = std::process::id();
            }
            result
        }
        Change::Save { appearance, owner } => {
            let preview = match appearance {
                Some(appearance) => {
                    preview_desktop_appearance::execute(
                        PreviewDesktopAppearance { appearance, owner },
                        desktop,
                        &ReloadFromFile,
                        &transaction,
                    )
                    .await
                }
                None => Ok(()),
            };
            preview.and_then(|()| save_desktop_appearance::execute(owner, desktop, &transaction))
        }
        Change::Revert(owner) => {
            revert_desktop_appearance::execute(owner, desktop, &ReloadFromFile, &transaction).await
        }
        Change::ReleaseProcess => match previous
            .as_ref()
            .filter(|preview| preview.process == std::process::id())
        {
            Some(preview) => {
                revert_desktop_appearance::execute(
                    preview.owner,
                    desktop,
                    &ReloadFromFile,
                    &transaction,
                )
                .await
            }
            None => Ok(()),
        },
    };
    persist_preview(settings, &desktop.state(), process)?;
    result
}

fn persist_preview(
    settings: &DesktopSettingsFile,
    state: &mimux_wire::ghostty::State,
    process: u32,
) -> anyhow::Result<()> {
    let path = preview_path(settings);
    if let Some(owner) = state.preview_owner {
        let appearance = SavedSettings {
            profile: None,
            appearance: state.appearance.clone(),
        };
        let preview = serde_json::to_vec(&json!({
            "appearance": appearance, "owner": owner,
            "owner_start": process_start(owner).unwrap_or_default(), "process": process,
            "process_start": process_start(process).unwrap_or_default(),
        }))?;
        if fs::read(&path).ok().as_ref() != Some(&preview) {
            replace_file(&path, &preview)?;
        }
    } else {
        match fs::remove_file(path) {
            Ok(()) => (),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => (),
            Err(error) => return Err(error.into()),
        }
    }
    // Also repairs an abandoned preview after a process died, even if the read made no change.
    settings.write_appearance_config(&state.appearance)?;
    Ok(())
}

fn process_start(process: u32) -> Option<String> {
    let stat = fs::read_to_string(format!("/proc/{process}/stat")).ok()?;
    stat.rsplit_once(')')?
        .1
        .split_whitespace()
        .nth(19)
        .map(str::to_owned)
}

impl Preview {
    fn alive(&self) -> bool {
        let running =
            |process, recorded: &str| process_start(process).is_some_and(|start| start == recorded);
        running(self.process, &self.process_start)
            && self
                .owner_start
                .as_deref()
                .is_some_and(|start| running(*self.owner.as_ref(), start))
    }
}

fn read_preview(settings: &DesktopSettingsFile) -> anyhow::Result<Option<Preview>> {
    let bytes = match fs::read(preview_path(settings)) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    let value: Value = serde_json::from_slice(&bytes)?;
    let number = |key: &str| {
        value[key]
            .as_u64()
            .context("invalid appearance preview metadata")
    };
    let appearance: SavedSettings = serde_json::from_value(value["appearance"].clone())?;
    Ok(Some(Preview {
        appearance: appearance.appearance,
        owner: PreviewOwner::try_new(number("owner")?.try_into()?)?,
        owner_start: value["owner_start"].as_str().map(str::to_owned),
        process: number("process")?.try_into()?,
        process_start: value["process_start"]
            .as_str()
            .context("invalid appearance preview process")?
            .to_owned(),
    }))
}

struct Transaction(DesktopSettingsFile);

impl DesktopSettings for Transaction {
    fn load(&self) -> anyhow::Result<SavedSettings> {
        self.0.load()
    }
    fn save(&self, settings: &SavedSettings) -> anyhow::Result<()> {
        let mut current = self.0.load()?;
        current.appearance = settings.appearance.clone();
        replace_file(&self.0.path, &serde_json::to_vec_pretty(&current)?)
    }
    fn write_config(&self, appearance: &Appearance) -> anyhow::Result<()> {
        self.0.write_appearance_config(appearance)
    }
    fn shader_file_size(&self, path: &Path) -> anyhow::Result<Option<u64>> {
        self.0.shader_file_size(path)
    }
}

struct ReloadFromFile;
impl DesktopRenderer for ReloadFromFile {
    fn reload(&self) -> impl Future<Output = anyhow::Result<()>> {
        std::future::ready(Ok(()))
    }
    fn tabs(&self) -> impl Future<Output = anyhow::Result<Vec<NativeTab>>> {
        std::future::ready(Err(anyhow::anyhow!("appearance does not manage tabs")))
    }
    fn update_tabs(&self, _: &NativeTabUpdate) -> impl Future<Output = anyhow::Result<()>> {
        std::future::ready(Err(anyhow::anyhow!("appearance does not manage tabs")))
    }
    fn create_picker_tab(&self) -> impl Future<Output = anyhow::Result<()>> {
        std::future::ready(Err(anyhow::anyhow!("appearance does not manage tabs")))
    }
    fn close_tab(&self, _: u64) -> impl Future<Output = anyhow::Result<()>> {
        std::future::ready(Err(anyhow::anyhow!("appearance does not manage tabs")))
    }
    fn focus_tab(&self, _: u64) -> impl Future<Output = anyhow::Result<()>> {
        std::future::ready(Err(anyhow::anyhow!("appearance does not manage tabs")))
    }
    fn set_tab_title(&self, _: u64, _: &str) -> impl Future<Output = anyhow::Result<()>> {
        std::future::ready(Err(anyhow::anyhow!("appearance does not manage tabs")))
    }
}

#[cfg(test)]
mod tests {
    use mimux_models::{connections::ConfiguredServerPort, ghostty::FontSize};

    use super::*;

    fn size(points: u16) -> Appearance {
        Appearance {
            font_size: Some(FontSize::try_new(points).unwrap()),
            ..Appearance::default()
        }
    }

    #[test]
    fn startup_and_profile_saves_preserve_a_live_peer_preview_and_its_saved_choice() {
        let directory = tempfile::tempdir().unwrap();
        let settings = DesktopSettingsFile::new(
            &directory.path().join("config.toml"),
            ConfiguredServerPort::try_new(7681).unwrap(),
        );
        fs::create_dir_all(settings.path.parent().unwrap()).unwrap();
        replace_file(
            &settings.path,
            &serde_json::to_vec(&SavedSettings {
                profile: Some(1),
                appearance: size(18),
            })
            .unwrap(),
        )
        .unwrap();
        let process = std::process::id();
        let start = process_start(process).unwrap();
        replace_file(
            &preview_path(&settings),
            &serde_json::to_vec(&json!({
                "appearance": SavedSettings { profile: None, appearance: size(22) },
                "owner": process, "owner_start": start, "process": process, "process_start": start,
            }))
            .unwrap(),
        )
        .unwrap();

        let peer = DesktopSettingsFile::new(
            &directory.path().join("config.toml"),
            ConfiguredServerPort::try_new(7681).unwrap(),
        );
        peer.save(&SavedSettings {
            profile: Some(2),
            appearance: Appearance::default(),
        })
        .unwrap();
        peer.write_config(&Appearance::default()).unwrap();
        assert_eq!(peer.load().unwrap().profile, Some(2));
        assert_eq!(peer.load().unwrap().appearance, size(18));
        assert_eq!(effective(&peer).unwrap(), size(22));
        assert!(
            fs::read_to_string(&peer.appearance_config)
                .unwrap()
                .contains("font-size = 22")
        );

        Transaction(peer.clone())
            .save(&SavedSettings {
                profile: Some(1),
                appearance: size(24),
            })
            .unwrap();
        assert_eq!(settings.load().unwrap().profile, Some(2));
        assert_eq!(settings.load().unwrap().appearance, size(24));
    }

    #[test]
    fn a_dead_or_reused_process_cannot_keep_its_preview_on_the_next_launch() {
        let process = std::process::id();
        let start = process_start(process).unwrap();
        let alive = Preview {
            appearance: size(22),
            owner: PreviewOwner::try_new(process).unwrap(),
            owner_start: Some(start.clone()),
            process,
            process_start: start.clone(),
        };
        assert!(alive.alive());
        let reused = format!("{start}-previous-process");
        for preview in [
            Preview {
                process_start: reused.clone(),
                ..alive.clone()
            },
            Preview {
                process: u32::MAX,
                ..alive.clone()
            },
        ] {
            assert!(!preview.alive());
        }
    }

    #[test]
    fn a_preview_ends_with_its_owner_or_without_a_recorded_owner() {
        let process = std::process::id();
        let start = process_start(process).unwrap();
        let alive = Preview {
            appearance: size(22),
            owner: PreviewOwner::try_new(process).unwrap(),
            owner_start: Some(start.clone()),
            process,
            process_start: start.clone(),
        };
        for preview in [
            Preview {
                owner: PreviewOwner::try_new(u32::MAX).unwrap(),
                ..alive.clone()
            },
            Preview {
                owner_start: Some(format!("{start}-previous-process")),
                ..alive.clone()
            },
            Preview {
                owner_start: None,
                ..alive.clone()
            },
        ] {
            assert!(!preview.alive());
        }
    }
}
