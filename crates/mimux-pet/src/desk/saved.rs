//! What Clawd keeps across restarts under `$XDG_STATE_HOME/mimux-pet`: his size, monitor,
//! position and walking bounds, and the usage widget's placement and account choices. Each file
//! is replaced whole; one
//! that cannot be read or parsed is logged and treated as never saved.

use std::{
    fs::{self, File},
    io::{self, Read},
    path::{Path, PathBuf},
};

use serde::{Serialize, de::DeserializeOwned};

use crate::state_file::write_atomically;

const STATE_DIRECTORY_NAME: &str = "mimux-pet";
/// Where the `clawd-stage` binary kept the same files.
const LEGACY_STATE_DIRECTORY_NAME: &str = "clawd-stage";

pub(super) const SCALE_FILE_NAME: &str = "desk-scale.json";
pub(super) const MONITOR_FILE_NAME: &str = "desk-monitor.json";
pub(super) const POSITION_FILE_NAME: &str = "desk-position";
pub(super) const BOUNDS_FILE_NAME: &str = "desk-bounds.json";
pub(super) const USAGE_WIDGET_FILE_NAME: &str = "desk-usage.json";
/// Every file the legacy binary saved, which a first start copies.
const LEGACY_FILE_NAMES: [&str; 5] = [
    SCALE_FILE_NAME,
    MONITOR_FILE_NAME,
    POSITION_FILE_NAME,
    BOUNDS_FILE_NAME,
    USAGE_WIDGET_FILE_NAME,
];
const FILE_BYTES_MAX: u64 = 4096;

fn state_home() -> Option<PathBuf> {
    std::env::var_os("XDG_STATE_HOME")
        .filter(|path| !path.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/state")))
}

pub(super) fn state_path(name: &str) -> Option<PathBuf> {
    Some(state_home()?.join(STATE_DIRECTORY_NAME).join(name))
}

/// Copies what the legacy binary saved into a state directory that does not exist yet, so the
/// first start keeps Clawd's size, place, and settings. The legacy directory stays for a rollback.
pub(super) fn copy_legacy_state() {
    let Some(state_home) = state_home() else {
        return;
    };
    if let Err(error) = copy_legacy_state_in(&state_home) {
        eprintln!(
            "could not copy Clawd's saved state from {}: {error}",
            state_home.join(LEGACY_STATE_DIRECTORY_NAME).display()
        );
    }
}

fn copy_legacy_state_in(state_home: &Path) -> io::Result<()> {
    let directory = state_home.join(STATE_DIRECTORY_NAME);
    let legacy_directory = state_home.join(LEGACY_STATE_DIRECTORY_NAME);
    if directory.try_exists()? || !legacy_directory.is_dir() {
        return Ok(());
    }
    // One rename makes the copy whole, so a copy cut short is retried rather than kept.
    let staging_directory = state_home.join(format!("{STATE_DIRECTORY_NAME}.tmp"));
    match fs::remove_dir_all(&staging_directory) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    fs::create_dir(&staging_directory)?;
    for name in LEGACY_FILE_NAMES {
        if let Some(text) = read(&legacy_directory.join(name)) {
            write_atomically(&staging_directory.join(name), text.as_bytes())?;
        }
    }
    fs::rename(&staging_directory, &directory)
}

/// The file's text, or `None` when it is missing, unreadable, or too large to be one Clawd wrote.
pub(super) fn read(path: &Path) -> Option<String> {
    let mut text = String::new();
    let read = File::open(path).and_then(|file| {
        file.take(FILE_BYTES_MAX + 1).read_to_string(&mut text)?;
        if text.len() as u64 > FILE_BYTES_MAX {
            return Err(io::Error::other(format!(
                "larger than {FILE_BYTES_MAX} bytes"
            )));
        }
        Ok(())
    });
    match read {
        Ok(()) => Some(text),
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => {
            eprintln!("ignoring {}: {error}", path.display());
            None
        }
    }
}

pub(super) fn load<T: DeserializeOwned>(name: &str) -> Option<T> {
    let path = state_path(name)?;
    let text = read(&path)?;
    serde_json::from_str(&text)
        .inspect_err(|error| eprintln!("ignoring {}: {error}", path.display()))
        .ok()
}

/// Saves `bytes` as the named file, logging a failure: losing a saved preference never stops Clawd.
pub(super) fn save_bytes(path: &Path, bytes: &[u8]) {
    let saved = path
        .parent()
        .map_or(Ok(()), fs::create_dir_all)
        .and_then(|()| write_atomically(path, bytes));
    if let Err(error) = saved {
        eprintln!("could not save {}: {error}", path.display());
    }
}

pub(super) fn save<T: Serialize>(name: &str, value: &T) {
    let Some(path) = state_path(name) else {
        return;
    };
    match serde_json::to_vec(value) {
        Ok(bytes) => save_bytes(&path, &bytes),
        Err(error) => eprintln!("could not save {}: {error}", path.display()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_or_oversized_file_reads_as_never_saved() -> io::Result<()> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("desk-bounds.json");
        assert_eq!(read(&path), None);

        fs::write(&path, vec![b' '; 4097])?;
        assert_eq!(read(&path), None);

        save_bytes(&path, b"{}");
        assert_eq!(read(&path).as_deref(), Some("{}"));
        Ok(())
    }

    #[test]
    fn a_first_start_copies_the_legacy_files_and_leaves_them_in_place() -> io::Result<()> {
        let state_home = tempfile::tempdir()?;
        let legacy_directory = state_home.path().join(LEGACY_STATE_DIRECTORY_NAME);
        let directory = state_home.path().join(STATE_DIRECTORY_NAME);
        fs::create_dir(&legacy_directory)?;
        fs::write(legacy_directory.join(POSITION_FILE_NAME), "0 776\n")?;
        fs::write(legacy_directory.join(SCALE_FILE_NAME), "200")?;
        fs::write(legacy_directory.join("desk.log"), "not saved state")?;
        let staging_directory = state_home
            .path()
            .join(format!("{STATE_DIRECTORY_NAME}.tmp"));
        fs::create_dir(&staging_directory)?;
        fs::write(staging_directory.join(BOUNDS_FILE_NAME), "cut short")?;

        copy_legacy_state_in(state_home.path())?;

        let mut copied = fs::read_dir(&directory)?
            .map(|entry| Ok(entry?.file_name()))
            .collect::<io::Result<Vec<_>>>()?;
        copied.sort();
        assert_eq!(copied, [POSITION_FILE_NAME, SCALE_FILE_NAME]);
        assert_eq!(
            read(&directory.join(POSITION_FILE_NAME)).as_deref(),
            Some("0 776\n")
        );
        assert_eq!(
            read(&legacy_directory.join(SCALE_FILE_NAME)).as_deref(),
            Some("200")
        );
        assert!(!staging_directory.exists());
        Ok(())
    }

    #[test]
    fn an_existing_state_directory_keeps_its_own_files() -> io::Result<()> {
        let state_home = tempfile::tempdir()?;
        let legacy_directory = state_home.path().join(LEGACY_STATE_DIRECTORY_NAME);
        let directory = state_home.path().join(STATE_DIRECTORY_NAME);
        fs::create_dir(&legacy_directory)?;
        fs::write(legacy_directory.join(SCALE_FILE_NAME), "200")?;
        fs::create_dir(&directory)?;

        copy_legacy_state_in(state_home.path())?;

        assert_eq!(read(&directory.join(SCALE_FILE_NAME)), None);
        Ok(())
    }
}
