//! What Clawd keeps across restarts under `$XDG_STATE_HOME/mimux-pet`: his size, monitor,
//! position and walking bounds, and the usage widget's placement and account choices. [The shared
//! state directory](mimux_client::local_server::pet_state) owns where they live, their legacy
//! copy, and how each is replaced whole; here one that cannot be read or parsed is logged and
//! treated as never saved, and a failed save is logged without stopping Clawd.

use std::path::{Path, PathBuf};

use mimux_client::local_server::pet_state::{self, PetStateDirectory};
pub(super) use mimux_client::local_server::pet_state::{
    BOUNDS_FILE_NAME, MONITOR_FILE_NAME, POSITION_FILE_NAME, SCALE_FILE_NAME,
    USAGE_WIDGET_FILE_NAME,
};
use serde::{Serialize, de::DeserializeOwned};

pub(super) fn state_directory() -> Option<PetStateDirectory> {
    PetStateDirectory::from_environment()
}

pub(super) fn state_path(name: &str) -> Option<PathBuf> {
    Some(state_directory()?.file_path(name))
}

/// Copies what the legacy binary saved into a state directory that does not exist yet, so the
/// first start keeps Clawd's size, place, and settings. The legacy directory stays for a rollback.
pub(super) fn copy_legacy_state() {
    let Some(state) = state_directory() else {
        return;
    };
    if let Err(error) = state.copy_legacy_state() {
        eprintln!(
            "could not copy Clawd's saved state into {}: {error}",
            state.path().display()
        );
    }
}

/// The file's text, or `None` when it is missing, unreadable, or too large to be one Clawd wrote.
pub(super) fn read(path: &Path) -> Option<String> {
    pet_state::read(path)
        .inspect_err(|error| eprintln!("ignoring {}: {error}", path.display()))
        .ok()
        .flatten()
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
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|()| pet_state::write_atomically(path, bytes));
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
