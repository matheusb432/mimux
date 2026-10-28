//! Port-scoped appearance transactions shared by the main and quake processes. The lock covers
//! only local files and appearance interactors with a no-op renderer; RPCs run outside it. Both
//! windows watch the generated configuration, so replacing it reloads every live surface.

use std::{
    fs::{self, File, OpenOptions},
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use anyhow::Context as _;
use mimux_application::ghostty::{
    Desktop, expire_desktop_preview,
    ports::{DesktopRenderer, DesktopSettings, NativeTab, NativeTabUpdate},
    preview_desktop_appearance::{self, PreviewDesktopAppearance, PreviewLease},
    revert_desktop_appearance, save_desktop_appearance,
};
use mimux_models::ghostty::{ActivationToken, Appearance, PreviewOwner};
use mimux_wire::ghostty::SavedSettings;
use serde_json::{Value, json};

use super::super::settings::{DesktopSettingsFile, replace_file};

pub(in crate::desktop) enum Change {
    Read,
    Preview {
        appearance: Appearance,
        owner: PreviewOwner,
        held: bool,
    },
    Save {
        appearance: Option<Appearance>,
        owner: PreviewOwner,
    },
    Revert(PreviewOwner),
    ReleaseProcess,
}

struct Preview {
    appearance: Appearance,
    owner: PreviewOwner,
    process: u32,
    process_start: String,
    renewed_ms: Option<u64>,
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
        lease: preview.renewed_ms.map_or(PreviewLease::Held, |renewed| {
            let elapsed = Duration::from_millis(now_ms().saturating_sub(renewed));
            PreviewLease::Renewable {
                now: Instant::now()
                    .checked_sub(elapsed)
                    .unwrap_or_else(Instant::now),
            }
        }),
    });
    desktop.synchronize_appearance(saved.appearance, preview);
    let transaction = Transaction(settings.clone());
    expire_desktop_preview::execute(Instant::now(), desktop, &ReloadFromFile, &transaction).await?;
    let mut renewed_ms = previous.as_ref().and_then(|preview| preview.renewed_ms);
    let mut process = previous
        .as_ref()
        .map_or(std::process::id(), |preview| preview.process);
    let result = match change {
        Change::Read => Ok(()),
        Change::Preview {
            appearance,
            owner,
            held,
        } => {
            let now = Instant::now();
            let result = preview_desktop_appearance::execute(
                PreviewDesktopAppearance {
                    appearance,
                    owner,
                    lease: if held {
                        PreviewLease::Held
                    } else {
                        PreviewLease::Renewable { now }
                    },
                },
                desktop,
                &ReloadFromFile,
                &transaction,
            )
            .await;
            if result.is_ok() {
                renewed_ms = (!held).then(now_ms);
                process = std::process::id();
            }
            result
        }
        Change::Save { appearance, owner } => {
            let preview = match appearance {
                Some(appearance) => {
                    preview_desktop_appearance::execute(
                        PreviewDesktopAppearance {
                            appearance,
                            owner,
                            lease: PreviewLease::Held,
                        },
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
    persist_preview(settings, &desktop.state(), process, renewed_ms)?;
    result
}

fn persist_preview(
    settings: &DesktopSettingsFile,
    state: &mimux_wire::ghostty::State,
    process: u32,
    renewed_ms: Option<u64>,
) -> anyhow::Result<()> {
    let path = preview_path(settings);
    if let Some(owner) = state.preview_owner {
        let appearance = SavedSettings {
            profile: None,
            appearance: state.appearance.clone(),
        };
        replace_file(
            &path,
            &serde_json::to_vec(&json!({
                "appearance": appearance, "owner": owner, "process": process,
                "process_start": process_start(process).unwrap_or_default(), "renewed_ms": renewed_ms,
            }))?,
        )?;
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

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .try_into()
        .unwrap_or(u64::MAX)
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
        process_start(self.process).is_some_and(|start| start == self.process_start)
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
        process: number("process")?.try_into()?,
        process_start: value["process_start"]
            .as_str()
            .context("invalid appearance preview process")?
            .to_owned(),
        renewed_ms: match &value["renewed_ms"] {
            Value::Null => None,
            value => Some(
                value
                    .as_u64()
                    .context("invalid appearance preview renewal")?,
            ),
        },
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
    fn present(&self, _: Option<&ActivationToken>) -> impl Future<Output = anyhow::Result<()>> {
        std::future::ready(Err(anyhow::anyhow!("appearance does not manage windows")))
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
        replace_file(&preview_path(&settings), &serde_json::to_vec(&json!({
            "appearance": SavedSettings { profile: None, appearance: size(22) },
            "owner": 7, "process": process, "process_start": process_start(process).unwrap(), "renewed_ms": null,
        })).unwrap()).unwrap();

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
        let mut preview = Preview {
            appearance: size(22),
            owner: PreviewOwner::try_new(7).unwrap(),
            process,
            process_start: process_start(process).unwrap(),
            renewed_ms: None,
        };
        assert!(preview.alive());
        preview.process_start.push_str("-previous-process");
        assert!(!preview.alive());
        preview.process = u32::MAX;
        assert!(!preview.alive());
    }
}
