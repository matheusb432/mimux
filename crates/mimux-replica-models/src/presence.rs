use thiserror::Error;

use crate::ReplicaModuleName;

/// Bounds the entries one module's presence list holds.
pub const PRESENCE_ENTRIES_MAX: usize = 1024;
/// Bounds one presence entry's bytes.
pub const PRESENCE_ENTRY_BYTES_MAX: usize = 4 * 1024;

/// One entry of a presence list, encoded by its module.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct PresenceEntry(Vec<u8>);

impl PresenceEntry {
    pub fn try_new(bytes: Vec<u8>) -> Result<Self, PresenceError> {
        if bytes.len() > PRESENCE_ENTRY_BYTES_MAX {
            return Err(PresenceError::EntryTooLarge);
        }
        Ok(Self(bytes))
    }

    #[must_use]
    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }

    #[must_use]
    pub fn into_bytes(self) -> Vec<u8> {
        self.0
    }
}

/// What a module on one box holds live and its peers follow, such as the tasks an agent is
/// working on there: each list replaces that module's previous list from the box, and lapses
/// when the box's stream ends, so nothing stores it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PresenceList {
    module: ReplicaModuleName,
    entries: Vec<PresenceEntry>,
}

impl PresenceList {
    pub fn try_new(
        module: ReplicaModuleName,
        entries: Vec<PresenceEntry>,
    ) -> Result<Self, PresenceError> {
        if entries.len() > PRESENCE_ENTRIES_MAX {
            return Err(PresenceError::TooManyEntries);
        }
        Ok(Self { module, entries })
    }

    #[must_use]
    pub const fn module(&self) -> &ReplicaModuleName {
        &self.module
    }

    #[must_use]
    pub fn entries(&self) -> &[PresenceEntry] {
        &self.entries
    }

    #[must_use]
    pub fn into_parts(self) -> (ReplicaModuleName, Vec<PresenceEntry>) {
        (self.module, self.entries)
    }
}

#[derive(Clone, Copy, Debug, Eq, Error, PartialEq)]
pub enum PresenceError {
    #[error("a presence list holds at most {PRESENCE_ENTRIES_MAX} entries")]
    TooManyEntries,
    #[error("a presence entry holds at most {PRESENCE_ENTRY_BYTES_MAX} bytes")]
    EntryTooLarge,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presence_lists_bound_their_entries_and_each_entry() {
        let module = ReplicaModuleName::try_new("tasks".to_owned()).unwrap();
        assert!(PresenceEntry::try_new(vec![0; PRESENCE_ENTRY_BYTES_MAX]).is_ok());
        assert_eq!(
            PresenceEntry::try_new(vec![0; PRESENCE_ENTRY_BYTES_MAX + 1]),
            Err(PresenceError::EntryTooLarge)
        );
        let entry = PresenceEntry::try_new(b"MUX-0489".to_vec()).unwrap();
        assert!(
            PresenceList::try_new(module.clone(), vec![entry.clone(); PRESENCE_ENTRIES_MAX])
                .is_ok()
        );
        assert_eq!(
            PresenceList::try_new(module, vec![entry; PRESENCE_ENTRIES_MAX + 1]),
            Err(PresenceError::TooManyEntries)
        );
    }
}
