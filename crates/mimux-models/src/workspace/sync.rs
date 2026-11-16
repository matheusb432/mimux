use thiserror::Error;

use super::WorkspaceRecord;
use crate::MachineName;

/// One life of a box's workspace store: a new database, or one an import replaced, takes another.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct WorkspaceStoreIncarnation(u64);

impl WorkspaceStoreIncarnation {
    #[must_use]
    pub const fn new(raw: u64) -> Self {
        Self(raw)
    }

    #[must_use]
    pub const fn get(self) -> u64 {
        self.0
    }
}

/// A position in a box's sequence of record changes, which peers' cursors follow.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct WorkspaceSyncRevision(u64);

impl WorkspaceSyncRevision {
    #[must_use]
    pub const fn new(raw: u64) -> Self {
        Self(raw)
    }

    #[must_use]
    pub const fn get(self) -> u64 {
        self.0
    }
}

/// How far a box pulled a peer's records.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WorkspaceCursor {
    pub incarnation: WorkspaceStoreIncarnation,
    pub sync_rev: WorkspaceSyncRevision,
}

impl WorkspaceCursor {
    /// The revision after which a box that announced `announcement` sends its records: the
    /// cursor's, unless the cursor follows another incarnation or runs past what the box holds,
    /// as a box put back to an older copy would, which sends everything again.
    #[must_use]
    pub fn resume_after(
        cursor: Option<Self>,
        announcement: &WorkspaceAnnouncement,
    ) -> WorkspaceSyncRevision {
        cursor
            .filter(|cursor| {
                cursor.incarnation == announcement.incarnation
                    && cursor.sync_rev <= announcement.sync_rev
            })
            .map_or_else(WorkspaceSyncRevision::default, |cursor| cursor.sync_rev)
    }
}

/// What a box streaming its records says first: who it is and how far its records run.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WorkspaceAnnouncement {
    pub machine: MachineName,
    pub incarnation: WorkspaceStoreIncarnation,
    pub sync_rev: WorkspaceSyncRevision,
}

/// Records in change order, and the revision a cursor reaches once it holds them, which may run
/// past the last record when later changes touched records the page left out.
#[derive(Clone, Debug, PartialEq)]
pub struct WorkspaceRecordPage {
    records: Vec<WorkspaceRecord>,
    through: WorkspaceSyncRevision,
}

impl WorkspaceRecordPage {
    pub fn try_new(
        records: Vec<WorkspaceRecord>,
        through: WorkspaceSyncRevision,
    ) -> Result<Self, WorkspaceRecordPageError> {
        if records
            .windows(2)
            .any(|pair| pair[0].sync_rev() >= pair[1].sync_rev())
        {
            return Err(WorkspaceRecordPageError::Unordered);
        }
        if records.last().is_some_and(|last| last.sync_rev() > through) {
            return Err(WorkspaceRecordPageError::ThroughBeforeRecords);
        }
        Ok(Self { records, through })
    }

    #[must_use]
    pub fn records(&self) -> &[WorkspaceRecord] {
        &self.records
    }

    #[must_use]
    pub const fn through(&self) -> WorkspaceSyncRevision {
        self.through
    }

    #[must_use]
    pub fn into_records(self) -> Vec<WorkspaceRecord> {
        self.records
    }
}

/// A record as it arrived, encoded, under the kind and key that name it, which may be a kind this
/// build does not know.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct EncodedWorkspaceRecord {
    pub kind: String,
    pub key: String,
    pub version: super::WorkspaceVersion,
    pub encoded: Vec<u8>,
}

/// A peer's record this build cannot read, such as one of a kind a newer peer added, kept as it
/// arrived to read again once this build can.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct UnreadWorkspaceRecord {
    pub record: EncodedWorkspaceRecord,
    /// Why this build cannot read it.
    pub reason: String,
}

#[derive(Clone, Copy, Debug, Eq, Error, PartialEq)]
pub enum WorkspaceRecordPageError {
    #[error("workspace records are not in change order")]
    Unordered,
    #[error("a workspace page runs through a revision before its records")]
    ThroughBeforeRecords,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cursor_resumes_only_within_the_incarnation_and_records_announced() {
        let announced = WorkspaceAnnouncement {
            machine: MachineName::try_new("gus".to_owned()).unwrap(),
            incarnation: WorkspaceStoreIncarnation::new(7),
            sync_rev: WorkspaceSyncRevision::new(40),
        };
        let resumed = |incarnation, sync_rev| {
            WorkspaceCursor::resume_after(
                Some(WorkspaceCursor {
                    incarnation: WorkspaceStoreIncarnation::new(incarnation),
                    sync_rev: WorkspaceSyncRevision::new(sync_rev),
                }),
                &announced,
            )
            .get()
        };
        assert_eq!(resumed(7, 30), 30);
        assert_eq!(resumed(7, 40), 40);
        assert_eq!(resumed(8, 30), 0);
        assert_eq!(resumed(7, 41), 0);
        assert_eq!(WorkspaceCursor::resume_after(None, &announced).get(), 0);
    }
}
