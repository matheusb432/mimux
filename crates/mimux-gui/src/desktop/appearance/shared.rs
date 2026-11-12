//! Port-scoped appearance transactions shared by the main and quake processes. The lock covers
//! only local files and appearance interactors with a no-op renderer; RPCs run outside it. Each
//! window watches its generated configuration, so replacing it reloads that window's surfaces.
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
use mimux_models::ghostty::{Appearance, DesktopWindow, PreviewOwner};
use mimux_wire::ghostty::{AppearancePreviewFile, SavedSettings};

use super::super::settings::DesktopSettingsFile;
use crate::atomic_write;

/// A request of the shared appearance; its appearance is boxed, so the other requests stay small.
pub(in crate::desktop) enum Change {
    Read,
    Preview {
        appearance: Box<Appearance>,
        owner: PreviewOwner,
    },
    Save {
        appearance: Option<Box<Appearance>>,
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

/// Tries at the lock, [`LOCK_RETRY_INTERVAL`] apart, for half a second in all: a bounded wait
/// rather than a blocking flock on another process that stopped mid-transaction.
const LOCK_ATTEMPTS: u32 = 100;
const LOCK_RETRY_INTERVAL: Duration = Duration::from_millis(5);

/// Takes the port's appearance lock, which the returned file holds, sleeping the thread while
/// another holds it.
pub(crate) fn lock(settings: &DesktopSettingsFile) -> anyhow::Result<File> {
    let file = lock_file(settings)?;
    for _ in 0..LOCK_ATTEMPTS {
        if try_lock(&file)? {
            return Ok(file);
        }
        std::thread::sleep(LOCK_RETRY_INTERVAL);
    }
    Err(busy())
}

/// [`lock`] for a task, which leaves the runtime's thread to other tasks while it waits.
async fn wait_for_lock(settings: &DesktopSettingsFile) -> anyhow::Result<File> {
    let file = lock_file(settings)?;
    for _ in 0..LOCK_ATTEMPTS {
        if try_lock(&file)? {
            return Ok(file);
        }
        tokio::time::sleep(LOCK_RETRY_INTERVAL).await;
    }
    Err(busy())
}

fn lock_file(settings: &DesktopSettingsFile) -> anyhow::Result<File> {
    let directory = settings
        .path()
        .parent()
        .context("settings have no directory")?;
    fs::create_dir_all(directory)?;
    Ok(OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(directory.join("appearance.lock"))?)
}

/// Whether `file` took the lock; `false` while another open file holds it, even in this process.
fn try_lock(file: &File) -> anyhow::Result<bool> {
    match file.try_lock() {
        Ok(()) => Ok(true),
        Err(std::fs::TryLockError::WouldBlock) => Ok(false),
        Err(std::fs::TryLockError::Error(error)) => Err(error.into()),
    }
}

fn busy() -> anyhow::Error {
    anyhow::anyhow!("appearance is busy; try again")
}

fn preview_path(settings: &DesktopSettingsFile) -> PathBuf {
    settings.path().with_file_name("appearance-preview.json")
}

/// The files whose changes a transaction should follow; their directory exists on return.
pub(in crate::desktop) fn watched_files(
    settings: &DesktopSettingsFile,
) -> anyhow::Result<Vec<PathBuf>> {
    if let Some(directory) = settings.path().parent() {
        fs::create_dir_all(directory)?;
    }
    Ok([settings.path().to_owned(), preview_path(settings)]
        .into_iter()
        .chain(
            DesktopWindow::ALL
                .into_iter()
                .map(|window| settings.appearance_config(window)),
        )
        .collect())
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
///
/// Waits for the lock as a task, then reads, replaces, and syncs the files on its thread while
/// the runtime moves its other tasks to another, which needs the multi-thread runtime.
pub(in crate::desktop) async fn execute(
    desktop: &mut Desktop,
    settings: &DesktopSettingsFile,
    change: Change,
) -> anyhow::Result<()> {
    let _lock = wait_for_lock(settings).await?;
    let runtime = tokio::runtime::Handle::current();
    tokio::task::block_in_place(|| runtime.block_on(transact(desktop, settings, change)))
}

/// [`execute`] while holding the lock; the renderer's futures are ready at once.
async fn transact(
    desktop: &mut Desktop,
    settings: &DesktopSettingsFile,
    change: Change,
) -> anyhow::Result<()> {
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
                PreviewDesktopAppearance {
                    appearance: *appearance,
                    owner,
                },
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
                        PreviewDesktopAppearance {
                            appearance: *appearance,
                            owner,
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
        let preview = serde_json::to_vec(&AppearancePreviewFile {
            appearance: SavedSettings {
                profile: None,
                appearance: state.appearance.clone(),
            },
            owner,
            owner_start: process_start(owner),
            process,
            process_start: process_start(process).unwrap_or_default(),
        })?;
        atomic_write::write_if_changed(&path, &preview)
            .with_context(|| format!("writing `{}`", path.display()))?;
    } else {
        match fs::remove_file(path) {
            Ok(()) => (),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => (),
            Err(error) => return Err(error.into()),
        }
    }
    // Also repairs an abandoned preview after a process died, even if the read made no change.
    settings.write_appearance_configs(&state.appearance)?;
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

/// The preview on file. A file that holds no preview counts as none, so the next transaction
/// replaces or removes it instead of every transaction failing on it.
fn read_preview(settings: &DesktopSettingsFile) -> anyhow::Result<Option<Preview>> {
    let path = preview_path(settings);
    let bytes = match fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    match Preview::decode(&bytes) {
        Ok(preview) => Ok(Some(preview)),
        Err(error) => {
            eprintln!(
                "appearance: ignoring `{}`, which holds no preview: {error:#}",
                path.display()
            );
            Ok(None)
        }
    }
}

impl Preview {
    fn decode(bytes: &[u8]) -> anyhow::Result<Self> {
        let file: AppearancePreviewFile = serde_json::from_slice(bytes)?;
        Ok(Self {
            appearance: file.appearance.appearance,
            owner: PreviewOwner::try_new(file.owner)?,
            owner_start: file.owner_start,
            process: file.process,
            process_start: file.process_start,
        })
    }
}

struct Transaction(DesktopSettingsFile);

impl DesktopSettings for Transaction {
    fn load(&self) -> anyhow::Result<SavedSettings> {
        self.0.load()
    }
    fn save(&self, settings: &SavedSettings) -> anyhow::Result<()> {
        self.0
            .update(|current| current.appearance = settings.appearance.clone())
    }
    fn write_config(&self, appearance: &Appearance) -> anyhow::Result<()> {
        self.0.write_appearance_configs(appearance)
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
    use mimux_models::{
        connections::ConfiguredServerPort,
        ghostty::{FontSize, WindowAppearance},
    };

    use super::*;

    fn size(points: u16) -> Appearance {
        Appearance::uniform(WindowAppearance {
            font_size: Some(FontSize::try_new(points).unwrap()),
            ..WindowAppearance::default()
        })
    }

    /// Settings in `directory` that saved profile 1 and a font size of 18 points.
    fn saved_settings(directory: &Path) -> DesktopSettingsFile {
        let settings = DesktopSettingsFile::new(
            &directory.join("config.toml"),
            ConfiguredServerPort::try_new(7681).unwrap(),
        );
        fs::create_dir_all(settings.path().parent().unwrap()).unwrap();
        atomic_write::replace(
            settings.path(),
            &serde_json::to_vec(&SavedSettings {
                profile: Some(1),
                appearance: size(18),
            })
            .unwrap(),
        )
        .unwrap();
        settings
    }

    #[test]
    fn startup_and_profile_saves_preserve_a_live_peer_preview_and_its_saved_choice() {
        let directory = tempfile::tempdir().unwrap();
        let settings = saved_settings(directory.path());
        let process = std::process::id();
        let start = process_start(process).unwrap();
        atomic_write::replace(
            &preview_path(&settings),
            &serde_json::to_vec(&AppearancePreviewFile {
                appearance: SavedSettings {
                    profile: None,
                    appearance: size(22),
                },
                owner: process,
                owner_start: Some(start.clone()),
                process,
                process_start: start,
            })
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
            fs::read_to_string(peer.appearance_config(DesktopWindow::Main))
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

    #[tokio::test(start_paused = true)]
    async fn a_task_waiting_for_the_lock_leaves_the_thread_to_other_tasks() {
        let directory = tempfile::tempdir().unwrap();
        let settings = saved_settings(directory.path());
        let held = lock(&settings).unwrap();
        let waiter = settings.clone();
        let waiting = tokio::spawn(async move { wait_for_lock(&waiter).await.map(drop) });
        tokio::task::yield_now().await;
        assert!(!waiting.is_finished());
        drop(held);
        waiting.await.unwrap().unwrap();
    }

    #[tokio::test(start_paused = true)]
    async fn a_task_gives_up_on_a_lock_held_past_the_bounded_wait() {
        let directory = tempfile::tempdir().unwrap();
        let settings = saved_settings(directory.path());
        let _held = lock(&settings).unwrap();
        let started = tokio::time::Instant::now();
        let error = wait_for_lock(&settings).await.unwrap_err();
        assert_eq!(error.to_string(), "appearance is busy; try again");
        assert_eq!(started.elapsed(), LOCK_RETRY_INTERVAL * LOCK_ATTEMPTS);
    }

    #[test]
    fn a_preview_file_that_holds_no_preview_counts_as_none() {
        let directory = tempfile::tempdir().unwrap();
        let settings = saved_settings(directory.path());
        for unreadable in [
            "not a preview".as_bytes(),
            br#"{"appearance": {}, "owner": 0, "process": 1, "process_start": "1"}"#,
        ] {
            fs::write(preview_path(&settings), unreadable).unwrap();
            assert_eq!(effective(&settings).unwrap(), size(18));
            assert!(!preview_ended(&settings));
        }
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
