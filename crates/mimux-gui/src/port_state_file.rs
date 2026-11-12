//! The JSON files in a port's directory that its windows keep their state in between launches.

use std::{
    fmt, fs, io,
    marker::PhantomData,
    path::{Path, PathBuf},
    sync::mpsc,
    thread,
    time::Duration,
};

use anyhow::Context as _;
use mimux_models::connections::ConfiguredServerPort;
use serde::{Serialize, de::DeserializeOwned};

use crate::{atomic_write, port_directory};

/// How long dropping a [`PortStateWriter`] waits for its last save to land.
const WRITER_FINISH_DURATION_MAX: Duration = Duration::from_secs(2);

/// A file in the port's directory holding a `Saved` as JSON.
pub struct PortStateFile<Saved> {
    path: PathBuf,
    saved: PhantomData<fn() -> Saved>,
}

impl<Saved> PortStateFile<Saved> {
    /// `name` in the port's directory beside `configuration`.
    #[must_use]
    pub fn new(configuration: &Path, port: ConfiguredServerPort, name: &str) -> Self {
        Self {
            path: port_directory::path(configuration, port).join(name),
            saved: PhantomData,
        }
    }

    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl<Saved: DeserializeOwned + Default> PortStateFile<Saved> {
    /// Reads the file; a missing file holds the default.
    pub fn load_or_default(&self) -> anyhow::Result<Saved> {
        let bytes = match fs::read(&self.path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Saved::default()),
            Err(error) => {
                return Err(error).with_context(|| format!("reading `{}`", self.path.display()));
            }
        };
        serde_json::from_slice(&bytes).with_context(|| format!("reading `{}`", self.path.display()))
    }
}

impl<Saved: Serialize> PortStateFile<Saved> {
    /// Replaces the file whole, so a crash leaves the previous state or the new one, and leaves a
    /// file that already holds `saved` untouched.
    pub fn save(&self, saved: &Saved) -> anyhow::Result<()> {
        let write = || -> anyhow::Result<()> {
            atomic_write::write_if_changed(&self.path, &serde_json::to_vec_pretty(saved)?)?;
            Ok(())
        };
        write().with_context(|| format!("writing `{}`", self.path.display()))
    }

    fn save_or_log(&self, saved: &Saved) {
        if let Err(error) = self.save(saved) {
            eprintln!("the window's state was not saved: {error:#}");
        }
    }
}

impl<Saved> Clone for PortStateFile<Saved> {
    fn clone(&self) -> Self {
        Self {
            path: self.path.clone(),
            saved: PhantomData,
        }
    }
}

impl<Saved> fmt::Debug for PortStateFile<Saved> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("PortStateFile")
            .field("path", &self.path)
            .finish()
    }
}

/// Saves a [`PortStateFile`] on a thread of its own, so a save returns without waiting for the
/// disk. Saves land in the order they were made, and one made while another is being written
/// replaces any still waiting, so the file ends holding the last. Failures are logged.
pub struct PortStateWriter<Saved> {
    file: PortStateFile<Saved>,
    /// Absent when the thread did not start, so saves happen on the caller's thread.
    thread: Option<WriterThread<Saved>>,
}

struct WriterThread<Saved> {
    saves: mpsc::Sender<Saved>,
    /// Disconnects once the thread wrote the last save.
    finished: mpsc::Receiver<()>,
}

impl<Saved: Serialize + Send + 'static> PortStateWriter<Saved> {
    #[must_use]
    pub fn start(file: PortStateFile<Saved>) -> Self {
        let (saves, waiting) = mpsc::channel::<Saved>();
        let (finishing, finished) = mpsc::channel::<()>();
        let written = file.clone();
        let started = thread::Builder::new()
            .name("state-writer".to_owned())
            .spawn(move || {
                let _finishing = finishing;
                while let Ok(saved) = waiting.recv() {
                    let latest = waiting.try_iter().last().unwrap_or(saved);
                    written.save_or_log(&latest);
                }
            });
        let thread = match started {
            Ok(_) => Some(WriterThread { saves, finished }),
            Err(error) => {
                eprintln!(
                    "`{}` is saved on the window's thread, as its writer did not start: {error}",
                    file.path.display()
                );
                None
            }
        };
        Self { file, thread }
    }

    pub fn save(&self, saved: Saved) {
        let unsent = match &self.thread {
            Some(thread) => thread.saves.send(saved).err().map(|unsent| unsent.0),
            None => Some(saved),
        };
        if let Some(saved) = unsent {
            self.file.save_or_log(&saved);
        }
    }
}

impl<Saved> Drop for PortStateWriter<Saved> {
    fn drop(&mut self) {
        let Some(WriterThread { saves, finished }) = self.thread.take() else {
            return;
        };
        drop(saves);
        if finished.recv_timeout(WRITER_FINISH_DURATION_MAX) == Err(mpsc::RecvTimeoutError::Timeout)
        {
            eprintln!(
                "`{}` was still being written after {} seconds",
                self.file.path.display(),
                WRITER_FINISH_DURATION_MAX.as_secs()
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::MetadataExt as _;

    use mimux_wire::quake::SavedQuake;

    use super::*;

    fn file(directory: &Path) -> PortStateFile<SavedQuake> {
        PortStateFile::new(
            &directory.join("config.toml"),
            ConfiguredServerPort::try_new(7681).unwrap(),
            "state.json",
        )
    }

    fn quake(profile: i64) -> SavedQuake {
        SavedQuake {
            profile: Some(profile),
            ..SavedQuake::default()
        }
    }

    #[test]
    fn a_missing_file_holds_the_default_and_an_unchanged_save_leaves_the_file_alone() {
        let directory = tempfile::tempdir().unwrap();
        let file = file(directory.path());
        assert_eq!(file.path(), directory.path().join("gui/7681/state.json"));
        assert_eq!(file.load_or_default().unwrap(), SavedQuake::default());

        let inode = || fs::metadata(file.path()).unwrap().ino();
        file.save(&quake(1)).unwrap();
        let written = inode();
        file.save(&quake(1)).unwrap();
        assert_eq!(inode(), written, "an unchanged save replaced the file");
        assert_eq!(file.load_or_default().unwrap(), quake(1));

        fs::write(file.path(), "{").unwrap();
        let error = format!("{:#}", file.load_or_default().unwrap_err());
        assert!(error.starts_with("reading `"), "{error}");
    }

    #[test]
    fn the_writer_leaves_the_last_save_once_dropped() {
        let directory = tempfile::tempdir().unwrap();
        let file = file(directory.path());
        let writer = PortStateWriter::start(file.clone());
        for profile in 1..=50 {
            writer.save(quake(profile));
        }
        drop(writer);
        assert_eq!(file.load_or_default().unwrap(), quake(50));
    }
}
