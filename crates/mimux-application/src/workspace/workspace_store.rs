//! Core's tables within the replica layer's transaction, which core's record kinds write through
//! the stores that keep shared caches coherent.

use mimux_models::{
    ProfileId,
    connections::PairedDeviceId,
    workspace::{SharedId, WorkspaceRecordId, WorkspaceRecordKind, WorkspaceRecordValue},
};
use mimux_replica_models::{ReplicaApplyRefusal, ReplicaVersion};

/// What applying a record changed beyond the record itself, which clients follow.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct WorkspaceApplied {
    /// The profiles whose projects changed, by their ID here.
    pub profiles: Vec<ProfileId>,
    /// The device a tombstone removed, whose sessions end here too.
    pub device_removed: Option<PairedDeviceId>,
    /// The device whose passcode was set or cleared, whose sessions end here too.
    pub device_passcode_changed: Option<PairedDeviceId>,
}

#[allow(async_fn_in_trait)]
pub trait WorkspaceStore<T>: Send + Sync {
    /// Writes a record's value, or deletes its aggregate for a tombstone. The records a deletion
    /// changes beyond its own, such as the profiles that used a deleted layout, take `version`
    /// unless they hold a later one, so a later edit the peer made to them still wins when it
    /// arrives; without one they take a new version of this box.
    async fn apply(
        &self,
        id: &WorkspaceRecordId,
        value: Option<&WorkspaceRecordValue>,
        version: Option<&ReplicaVersion>,
        tx: &mut T,
    ) -> anyhow::Result<Result<WorkspaceApplied, ReplicaApplyRefusal>>;
    /// Empties every project's saved tabs, which adopting a peer's workspace replaces whole, so
    /// that a tab moving between projects on the way clashes with nothing.
    async fn clear_project_tabs(&self, tx: &mut T) -> anyhow::Result<()>;
    /// Gives the aggregate of `kind` held under `held` the shared ID `taken`, as adopting a
    /// peer's identities does.
    async fn rename_shared_id(
        &self,
        kind: WorkspaceRecordKind,
        held: &SharedId,
        taken: &SharedId,
        tx: &mut T,
    ) -> anyhow::Result<()>;
}
