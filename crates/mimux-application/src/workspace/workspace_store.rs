//! The workspace store's capabilities within a write transaction, which the applier uses to take
//! a peer's records through the stores that keep shared caches coherent.

use mimux_models::{
    MachineName, ProfileId,
    connections::PairedDeviceId,
    workspace::{
        EncodedWorkspaceRecord, SharedId, WORKSPACE_CLOCK_LEAD_MAX, WorkspaceCursor, WorkspaceHlc,
        WorkspaceRecordId, WorkspaceRecordKind, WorkspaceRecordValue, WorkspaceSyncRevision,
        WorkspaceVersion,
    },
};

/// Why a record from a peer does not apply here yet.
#[derive(Clone, Debug, Eq, PartialEq, thiserror::Error)]
pub enum WorkspaceApplyRefusal {
    /// A record it references has not arrived here.
    #[error("it references {0}, which this box does not hold yet")]
    MissingReference(String),
    /// It holds a value another record here holds, which only one may.
    #[error("it clashes with another record here: {0}")]
    Clash(String),
    /// It is a tombstone of a record that something here still references.
    #[error("something here still references it")]
    Referenced,
    /// This database rejects its values.
    #[error("this box rejects its values: {0}")]
    Invalid(String),
    /// Its version reads further ahead of this box's clock than a clock may run, which taking it
    /// would carry into every later version here.
    #[error(
        "its version runs more than {} minutes ahead of this box's clock; check both boxes' clocks",
        WORKSPACE_CLOCK_LEAD_MAX.as_secs() / 60
    )]
    ClockAhead,
}

/// What applying a record changed beyond the record itself, which clients follow.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct WorkspaceApplied {
    /// The profiles whose projects changed, by their ID here.
    pub profiles: Vec<ProfileId>,
    /// The device a tombstone removed, whose sessions end here too.
    pub device_removed: Option<PairedDeviceId>,
}

#[allow(async_fn_in_trait)]
pub trait WorkspaceStore<T>: Send + Sync {
    /// Leaves this transaction's writes unstamped, since each applied record takes the version
    /// its peer gave it, until [`Self::end_applying`].
    async fn begin_applying(&self, tx: &mut T) -> anyhow::Result<()>;
    async fn end_applying(&self, tx: &mut T) -> anyhow::Result<()>;
    /// The version a record holds here, tombstone or not.
    async fn record_version(
        &self,
        id: &WorkspaceRecordId,
        tx: &mut T,
    ) -> anyhow::Result<Option<WorkspaceVersion>>;
    /// Gives a record `version` at the next place in this box's change sequence.
    async fn put_record_version(
        &self,
        id: &WorkspaceRecordId,
        version: &WorkspaceVersion,
        deleted: bool,
        tx: &mut T,
    ) -> anyhow::Result<()>;
    /// Stamps a live record with a new version of this box, as a local write would.
    async fn stamp(&self, id: &WorkspaceRecordId, tx: &mut T) -> anyhow::Result<()>;
    /// Stamps a deleted record's tombstone with a new version of this box, as a local delete
    /// would.
    async fn stamp_deleted(&self, id: &WorkspaceRecordId, tx: &mut T) -> anyhow::Result<()>;
    /// Empties every project's saved tabs, which adopting a peer's workspace replaces whole, so
    /// that a tab moving between projects on the way clashes with nothing.
    async fn clear_project_tabs(&self, tx: &mut T) -> anyhow::Result<()>;
    /// Advances this box's clock past a reading it received.
    async fn receive_clock(&self, received: WorkspaceHlc, tx: &mut T) -> anyhow::Result<()>;
    /// Writes a record's value, or deletes its aggregate for a tombstone. The records a deletion
    /// changes beyond its own, such as the profiles that used a deleted layout, take `version`
    /// unless they hold a later one, so a later edit the peer made to them still wins when it
    /// arrives; without one they take a new version of this box.
    async fn apply(
        &self,
        id: &WorkspaceRecordId,
        value: Option<&WorkspaceRecordValue>,
        version: Option<&WorkspaceVersion>,
        tx: &mut T,
    ) -> anyhow::Result<Result<WorkspaceApplied, WorkspaceApplyRefusal>>;
    /// Moves `peer`'s cursor, unless this box left it meanwhile; returns whether it holds `peer`.
    async fn put_peer_cursor(
        &self,
        peer: &MachineName,
        cursor: WorkspaceCursor,
        now_unix_millis: i64,
        tx: &mut T,
    ) -> anyhow::Result<bool>;
    /// Keeps an encoded record that does not apply yet, replacing what it parked for the same
    /// record.
    /// Keeps a record that cannot apply yet, as it arrived.
    async fn park(
        &self,
        record: &EncodedWorkspaceRecord,
        reason: &str,
        now_unix_millis: i64,
        tx: &mut T,
    ) -> anyhow::Result<()>;
    /// The encoded records parked here.
    async fn parked(&self, tx: &mut T) -> anyhow::Result<Vec<Vec<u8>>>;
    async fn unpark(&self, id: &WorkspaceRecordId, tx: &mut T) -> anyhow::Result<()>;
    /// The last place in this box's change sequence.
    async fn sync_rev(&self, tx: &mut T) -> anyhow::Result<WorkspaceSyncRevision>;
    /// Gives the record of `kind` held under `held` the shared ID `taken`, as adopting a peer's
    /// identities does; its version goes with the old ID.
    async fn rename_shared_id(
        &self,
        kind: WorkspaceRecordKind,
        held: &SharedId,
        taken: &SharedId,
        tx: &mut T,
    ) -> anyhow::Result<()>;
    /// Starts replicating `peer`, pulling its records from the start; joining it again keeps its
    /// cursor.
    async fn join_peer(
        &self,
        peer: &MachineName,
        now_unix_millis: i64,
        tx: &mut T,
    ) -> anyhow::Result<()>;
}
