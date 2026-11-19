use crate::MachineName;

/// One life of a box's replica store: a new database, or one an import replaced, takes another.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct ReplicaStoreIncarnation(u64);

impl ReplicaStoreIncarnation {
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
pub struct ReplicaSyncRevision(u64);

impl ReplicaSyncRevision {
    #[must_use]
    pub const fn new(raw: u64) -> Self {
        Self(raw)
    }

    #[must_use]
    pub const fn get(self) -> u64 {
        self.0
    }
}

/// How a box encodes the records it streams. A box reads only streams of its own format, since
/// an older one names kinds without their module and carries values in core's own fields.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct ReplicaFormat(u32);

impl ReplicaFormat {
    #[must_use]
    pub const fn new(raw: u32) -> Self {
        Self(raw)
    }

    #[must_use]
    pub const fn get(self) -> u32 {
        self.0
    }
}

/// The format this build streams and reads: kinds named `<module>.<kind>` with values as their
/// module's bytes, and core's projects with their catalogue fields and groups.
pub const REPLICA_FORMAT: ReplicaFormat = ReplicaFormat::new(3);

/// How far a box pulled a peer's records.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ReplicaCursor {
    pub incarnation: ReplicaStoreIncarnation,
    pub sync_rev: ReplicaSyncRevision,
}

impl ReplicaCursor {
    /// The revision after which a box that announced `announcement` sends its records: the
    /// cursor's, unless the cursor follows another incarnation or runs past what the box holds,
    /// as a box put back to an older copy would, which sends everything again.
    #[must_use]
    pub fn resume_after(
        cursor: Option<Self>,
        announcement: &ReplicaAnnouncement,
    ) -> ReplicaSyncRevision {
        cursor
            .filter(|cursor| {
                cursor.incarnation == announcement.incarnation
                    && cursor.sync_rev <= announcement.sync_rev
            })
            .map_or_else(ReplicaSyncRevision::default, |cursor| cursor.sync_rev)
    }
}

/// What a box streaming its records says first: who it is, how far its records run, and how it
/// encodes them.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ReplicaAnnouncement {
    pub machine: MachineName,
    pub incarnation: ReplicaStoreIncarnation,
    pub sync_rev: ReplicaSyncRevision,
    pub format: ReplicaFormat,
}

impl ReplicaAnnouncement {
    /// Whether this build reads the records that follow the announcement.
    #[must_use]
    pub fn readable(&self) -> bool {
        self.format == REPLICA_FORMAT
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn announced(format: ReplicaFormat) -> ReplicaAnnouncement {
        ReplicaAnnouncement {
            machine: MachineName::try_new("gus".to_owned()).unwrap(),
            incarnation: ReplicaStoreIncarnation::new(7),
            sync_rev: ReplicaSyncRevision::new(40),
            format,
        }
    }

    #[test]
    fn a_cursor_resumes_only_within_the_incarnation_and_records_announced() {
        let announced = announced(REPLICA_FORMAT);
        let resumed = |incarnation, sync_rev| {
            ReplicaCursor::resume_after(
                Some(ReplicaCursor {
                    incarnation: ReplicaStoreIncarnation::new(incarnation),
                    sync_rev: ReplicaSyncRevision::new(sync_rev),
                }),
                &announced,
            )
            .get()
        };
        assert_eq!(resumed(7, 30), 30);
        assert_eq!(resumed(7, 40), 40);
        assert_eq!(resumed(8, 30), 0);
        assert_eq!(resumed(7, 41), 0);
        assert_eq!(ReplicaCursor::resume_after(None, &announced).get(), 0);
    }

    #[test]
    fn a_box_reads_only_streams_of_its_own_format() {
        assert!(announced(REPLICA_FORMAT).readable());
        assert!(!announced(ReplicaFormat::new(0)).readable());
        assert!(!announced(ReplicaFormat::new(REPLICA_FORMAT.get() + 1)).readable());
    }
}
