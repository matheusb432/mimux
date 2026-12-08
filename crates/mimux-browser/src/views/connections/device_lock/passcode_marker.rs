//! The sticky local marker that this device has a passcode, holding when the app learned it, so
//! the lock holds offline and across launches, and a later clear on a box can be told apart from
//! an older one.

use std::{fmt, str::FromStr};

use jiff::Timestamp;

use crate::shared::browser_storage::{BrowserStorageKey, local_storage};

const PASSCODE_MARKER_KEY_NAME: &str = "mimux.device.passcode.v1";
const PASSCODE_MARKER_STORAGE_KEY: BrowserStorageKey<PasscodeMarker> =
    BrowserStorageKey::new(PASSCODE_MARKER_KEY_NAME);

/// The local storage keys, by prefix, that reveal the workspace: the saved snapshot, the last place
/// the app showed, the recent project contexts, and the recent agent prompts. A device that turns
/// out to have a passcode forgets them, since its lock could not hide them, and their owners write
/// them only through [`workspace_storage`].
const WORKSPACE_STORAGE_KEY_PREFIXES: [&str; 4] = [
    "mimux.snapshot.",
    "mimux.workspace.v1",
    "mimux.workspace.contexts.",
    "mimux.tasks.sessionChoices.",
];

/// That this device has a passcode, learned at `set_at` by this device's clock.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct PasscodeMarker {
    pub(crate) set_at: Timestamp,
}

impl FromStr for PasscodeMarker {
    type Err = ();

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        let seconds = value.parse::<i64>().map_err(|_| ())?;
        Ok(Self {
            set_at: Timestamp::from_second(seconds).map_err(|_| ())?,
        })
    }
}

impl fmt::Display for PasscodeMarker {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}", self.set_at.as_second())
    }
}

/// The marker this device keeps; a damaged one still marks the device, from the earliest time,
/// so any clear a box reports removes it.
pub(crate) fn load() -> Option<PasscodeMarker> {
    let stored = local_storage()?
        .get_item(PASSCODE_MARKER_KEY_NAME)
        .ok()
        .flatten()?;
    Some(stored.parse().unwrap_or(PasscodeMarker {
        set_at: Timestamp::UNIX_EPOCH,
    }))
}

/// Whether this device keeps the marker.
pub(crate) fn is_set() -> bool {
    load().is_some()
}

pub(crate) fn keep(marker: PasscodeMarker) {
    if let Some(storage) = local_storage() {
        let _ = PASSCODE_MARKER_STORAGE_KEY.write(&storage, &marker);
    }
}

pub(crate) fn forget() {
    if let Some(storage) = local_storage() {
        let _ = PASSCODE_MARKER_STORAGE_KEY.remove(&storage);
    }
}

/// Local storage for what reveals the workspace, while this device keeps no marker; none on a
/// device with a passcode, or when the marker cannot be read.
pub(crate) fn workspace_storage() -> Option<web_sys::Storage> {
    let storage = local_storage()?;
    matches!(storage.get_item(PASSCODE_MARKER_KEY_NAME), Ok(None)).then_some(storage)
}

/// Deletes the saved workspace and the other keys that reveal it.
pub(crate) fn forget_saved_workspace() {
    let Some(storage) = local_storage() else {
        return;
    };
    let keys = (0..storage.length().unwrap_or(0))
        .filter_map(|index| storage.key(index).ok().flatten())
        .filter(|key| reveals_workspace(key))
        .collect::<Vec<_>>();
    for key in keys {
        let _ = storage.remove_item(&key);
    }
}

/// Whether the local storage key `key` reveals the workspace.
pub(crate) fn reveals_workspace(key: &str) -> bool {
    WORKSPACE_STORAGE_KEY_PREFIXES
        .iter()
        .any(|prefix| key.starts_with(prefix))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_marker_reads_back_the_second_it_was_set() {
        let marker = PasscodeMarker {
            set_at: Timestamp::from_second(1_800_000_000).unwrap(),
        };
        assert_eq!(marker.to_string().parse::<PasscodeMarker>(), Ok(marker));
        assert!("yesterday".parse::<PasscodeMarker>().is_err());
    }

    #[test]
    fn only_the_saved_workspace_places_and_prompts_reveal_the_workspace() {
        for key in [
            "mimux.snapshot.workspace",
            "mimux.snapshot.https://tower.example",
            "mimux.workspace.v1",
            "mimux.workspace.contexts.v1",
            "mimux.tasks.sessionChoices.v1",
        ] {
            assert!(reveals_workspace(key), "{key}");
        }
        for key in [
            "mimux.device.passcode.v1",
            "mimux.device.credential",
            "mimux.wake_relay.v2",
            "mimux.theme",
            "mimux.snapshots",
            "mimux.files.sortOrder",
            "mimux.workspace.resumeLastSessionOnStartup",
            "mimux.workspace.swipeRailPreview",
        ] {
            assert!(!reveals_workspace(key), "{key}");
        }
    }
}
