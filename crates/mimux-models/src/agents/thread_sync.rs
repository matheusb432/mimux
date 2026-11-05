//! What hosts exchange to replicate agent threads: each host's own rows, threads and the reviews
//! it wrote, in its sync revision order after the cursor an observer pulled to.

use super::{
    AgentHostName, AgentStoreIncarnation, AgentSyncRevision, AgentThread, AgentThreadKey,
    AgentThreadReview,
};

/// How far an observer pulled a host's rows: the store incarnation it pulled from and the last
/// sync revision it holds every row through.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct AgentSyncCursor {
    pub incarnation: AgentStoreIncarnation,
    pub sync_rev: AgentSyncRevision,
}

impl AgentSyncCursor {
    /// The revision after which a host that made `announcement` sends its rows to an observer
    /// at `cursor`: the cursor's own within the announced incarnation, up to the announced
    /// revision, else the start. Another incarnation numbers its rows anew, and a cursor past
    /// the announced revision pulled from a store whose file was put back to an older copy.
    #[must_use]
    pub fn resume_after(
        cursor: Option<Self>,
        announcement: &AgentSyncAnnouncement,
    ) -> AgentSyncRevision {
        cursor
            .filter(|cursor| {
                cursor.incarnation == announcement.incarnation
                    && cursor.sync_rev <= announcement.sync_rev
            })
            .map_or(AgentSyncRevision::default(), |cursor| cursor.sync_rev)
    }
}

/// What a host's watcher tells a replicating observer first: whom it dialed, the incarnation its
/// rows belong to, and the last sync revision its rows took.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AgentSyncAnnouncement {
    pub host: AgentHostName,
    pub incarnation: AgentStoreIncarnation,
    pub sync_rev: AgentSyncRevision,
}

/// One of a host's own rows.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum AgentSyncRowContent {
    Thread(Box<AgentThread>),
    /// A review the host wrote of `key`, a thread any host may own.
    Review {
        key: AgentThreadKey,
        review: AgentThreadReview,
    },
}

/// One of a host's own rows at the sync revision it took.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AgentSyncRow {
    pub sync_rev: AgentSyncRevision,
    pub content: AgentSyncRowContent,
}

/// A run of one host's own rows in its sync revision order, and the revision through which an
/// observer that merged it holds every row of the host.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct AgentSyncRows {
    rows: Vec<AgentSyncRow>,
    through: AgentSyncRevision,
}

#[derive(Clone, Copy, Debug, thiserror::Error, Eq, PartialEq)]
pub enum AgentSyncRowsError {
    #[error("a host's rows come in their sync revision order, each once")]
    Unordered,
    #[error("a run of rows holds every row through a revision no lower than its last")]
    ThroughBeforeRows,
}

impl AgentSyncRows {
    pub fn try_new(
        rows: Vec<AgentSyncRow>,
        through: AgentSyncRevision,
    ) -> Result<Self, AgentSyncRowsError> {
        if rows
            .windows(2)
            .any(|pair| pair[0].sync_rev >= pair[1].sync_rev)
        {
            return Err(AgentSyncRowsError::Unordered);
        }
        if rows.last().is_some_and(|last| last.sync_rev > through) {
            return Err(AgentSyncRowsError::ThroughBeforeRows);
        }
        Ok(Self { rows, through })
    }

    #[must_use]
    pub fn rows(&self) -> &[AgentSyncRow] {
        &self.rows
    }

    #[must_use]
    pub const fn through(&self) -> AgentSyncRevision {
        self.through
    }

    #[must_use]
    pub fn into_rows(self) -> Vec<AgentSyncRow> {
        self.rows
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agents::thread::tests::{thread, version};

    fn row(sync_rev: u64) -> AgentSyncRow {
        AgentSyncRow {
            sync_rev: AgentSyncRevision::new(sync_rev),
            content: AgentSyncRowContent::Thread(Box::new(thread("tower", version(0, 1), 1))),
        }
    }

    #[test]
    fn a_cursor_resumes_only_within_the_incarnation_it_pulled_from_and_up_to_its_revision() {
        let announced = AgentSyncAnnouncement {
            host: crate::agents::thread::tests::host("tower"),
            incarnation: AgentStoreIncarnation::new(7),
            sync_rev: AgentSyncRevision::new(40),
        };
        let resumed = |incarnation, sync_rev| {
            AgentSyncCursor::resume_after(
                Some(AgentSyncCursor {
                    incarnation: AgentStoreIncarnation::new(incarnation),
                    sync_rev: AgentSyncRevision::new(sync_rev),
                }),
                &announced,
            )
        };
        assert_eq!(resumed(7, 30), AgentSyncRevision::new(30));
        assert_eq!(resumed(7, 40), AgentSyncRevision::new(40));
        assert_eq!(resumed(8, 30), AgentSyncRevision::new(0));
        // A cursor past what the host's store holds pulled from rows the store no longer has.
        assert_eq!(resumed(7, 41), AgentSyncRevision::new(0));
        assert_eq!(
            AgentSyncCursor::resume_after(None, &announced),
            AgentSyncRevision::new(0)
        );
    }

    #[test]
    fn rows_run_in_revision_order_up_to_the_revision_they_hold_through() {
        let through = AgentSyncRevision::new(9);
        assert!(AgentSyncRows::try_new(vec![row(2), row(5)], through).is_ok());
        assert!(AgentSyncRows::try_new(Vec::new(), through).is_ok());
        assert_eq!(
            AgentSyncRows::try_new(vec![row(5), row(2)], through),
            Err(AgentSyncRowsError::Unordered)
        );
        assert_eq!(
            AgentSyncRows::try_new(vec![row(5), row(5)], through),
            Err(AgentSyncRowsError::Unordered)
        );
        assert_eq!(
            AgentSyncRows::try_new(vec![row(10)], through),
            Err(AgentSyncRowsError::ThroughBeforeRows)
        );
    }
}
