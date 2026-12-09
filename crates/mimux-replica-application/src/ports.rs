//! What the layer needs from the database and from each module that registers record kinds.

use std::collections::BTreeMap;

use mimux_replica_models::{
    EncodedRecordValue, MachineName, RecordEnvelope, RecordKey, RecordKindName, RecordKindSpec,
    RecordName, ReplicaApplyRefusal, ReplicaCursor, ReplicaHlc, ReplicaStoreIncarnation,
    ReplicaSyncRevision, ReplicaVersion, ReplicaWallTime,
};

/// A connection or transaction to the one database every module's tables share.
pub trait ReplicaConnection: Send {
    fn sqlite(&mut self) -> &mut sqlx::SqliteConnection;
}

impl ReplicaConnection for sqlx::SqliteConnection {
    fn sqlite(&mut self) -> &mut sqlx::SqliteConnection {
        self
    }
}

impl ReplicaConnection for sqlx::Transaction<'static, sqlx::Sqlite> {
    fn sqlite(&mut self) -> &mut sqlx::SqliteConnection {
        self
    }
}

/// A transaction the layer's operations complete. Dropping one uncommitted rolls it back.
#[allow(async_fn_in_trait)]
pub trait ReplicaTransaction: ReplicaConnection {
    async fn commit(self) -> anyhow::Result<()>;
    async fn rollback(self) -> anyhow::Result<()>;
    /// Marks a point the transaction can return to, undoing only what follows it.
    async fn savepoint(&mut self) -> anyhow::Result<()>;
    /// Keeps what followed the last savepoint.
    async fn release_savepoint(&mut self) -> anyhow::Result<()>;
    /// Undoes what followed the last savepoint and releases it.
    async fn rollback_to_savepoint(&mut self) -> anyhow::Result<()>;
}

impl ReplicaTransaction for sqlx::Transaction<'static, sqlx::Sqlite> {
    async fn commit(self) -> anyhow::Result<()> {
        Ok(sqlx::Transaction::commit(self).await?)
    }

    async fn rollback(self) -> anyhow::Result<()> {
        Ok(sqlx::Transaction::rollback(self).await?)
    }

    async fn savepoint(&mut self) -> anyhow::Result<()> {
        sqlx::query("SAVEPOINT replica_record")
            .execute(&mut **self)
            .await?;
        Ok(())
    }

    async fn release_savepoint(&mut self) -> anyhow::Result<()> {
        sqlx::query("RELEASE replica_record")
            .execute(&mut **self)
            .await?;
        Ok(())
    }

    async fn rollback_to_savepoint(&mut self) -> anyhow::Result<()> {
        sqlx::query("ROLLBACK TO replica_record; RELEASE replica_record")
            .execute(&mut **self)
            .await?;
        Ok(())
    }
}

/// The database the layer writes through: its write transactions go through whatever keeps the
/// modules' caches coherent.
#[allow(async_fn_in_trait)]
pub trait ReplicaDb: Send + Sync + 'static {
    type Transaction: ReplicaTransaction;
    /// A transaction that only reads, which sees one state of the database.
    type ReadTransaction: ReplicaTransaction;
    type Store: ReplicaStore;

    async fn begin_write(&self) -> anyhow::Result<Self::Transaction>;
    async fn begin_read(&self) -> anyhow::Result<Self::ReadTransaction>;
    fn replica_store(&self) -> Self::Store;
}

/// A box's store as its peers see it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ReplicaStoreIdentity {
    pub machine: MachineName,
    pub incarnation: ReplicaStoreIncarnation,
    pub sync_rev: ReplicaSyncRevision,
}

/// A peer this box joined, and how far it pulled the peer's records.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ReplicaPeer {
    pub machine: MachineName,
    /// `None` until the first page from the peer applied.
    pub cursor: Option<ReplicaCursor>,
    pub joined_at: ReplicaWallTime,
    pub synced_at: Option<ReplicaWallTime>,
}

/// A record that waits to apply, as it arrived, and why.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ParkedRecord {
    pub name: RecordName,
    pub version: ReplicaVersion,
    pub value: Option<EncodedRecordValue>,
    pub reason: String,
}

/// A record's place in the change sequence, as the store holds it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct StoredRecord {
    pub name: RecordName,
    pub version: ReplicaVersion,
    pub sync_rev: ReplicaSyncRevision,
    pub deleted: bool,
}

/// The layer's own tables: the store's identity and clock, each record's version and place in
/// the change sequence, the peers and their cursors, and the parked records.
#[allow(async_fn_in_trait)]
pub trait ReplicaStore: Send + Sync {
    /// The store's identity, or none before it opens.
    async fn identity<C: ReplicaConnection>(
        &self,
        connection: &mut C,
    ) -> anyhow::Result<Option<ReplicaStoreIdentity>>;
    /// Starts the store when the database has none, past every version it already holds.
    async fn start<C: ReplicaConnection>(
        &self,
        fresh_incarnation: ReplicaStoreIncarnation,
        connection: &mut C,
    ) -> anyhow::Result<()>;
    /// Whether an import replaced the store, so its live records take new versions.
    async fn restamp_marked<C: ReplicaConnection>(
        &self,
        connection: &mut C,
    ) -> anyhow::Result<bool>;
    async fn clear_restamp<C: ReplicaConnection>(&self, connection: &mut C) -> anyhow::Result<()>;
    /// Every record the store versions, live or deleted.
    async fn records<C: ReplicaConnection>(
        &self,
        connection: &mut C,
    ) -> anyhow::Result<Vec<StoredRecord>>;
    /// The records that changed after `after` through `through`, in change order, at most
    /// `limit`.
    async fn changed_records<C: ReplicaConnection>(
        &self,
        after: ReplicaSyncRevision,
        through: ReplicaSyncRevision,
        limit: usize,
        connection: &mut C,
    ) -> anyhow::Result<Vec<StoredRecord>>;
    /// Leaves this transaction's writes unstamped, since each applied record takes the version
    /// its peer gave it, until [`Self::end_applying`].
    async fn begin_applying<C: ReplicaConnection>(&self, connection: &mut C) -> anyhow::Result<()>;
    async fn end_applying<C: ReplicaConnection>(&self, connection: &mut C) -> anyhow::Result<()>;
    /// The version a record holds here, tombstone or not.
    async fn record_version<C: ReplicaConnection>(
        &self,
        name: &RecordName,
        connection: &mut C,
    ) -> anyhow::Result<Option<ReplicaVersion>>;
    /// Gives a record `version` at the next place in this box's change sequence.
    async fn put_record_version<C: ReplicaConnection>(
        &self,
        name: &RecordName,
        version: &ReplicaVersion,
        deleted: bool,
        connection: &mut C,
    ) -> anyhow::Result<()>;
    /// Stamps a record with a new version of this box, as a local write would, live or as a
    /// tombstone; it lets the stamp through while a page applies.
    async fn stamp<C: ReplicaConnection>(
        &self,
        name: &RecordName,
        deleted: bool,
        connection: &mut C,
    ) -> anyhow::Result<()>;
    /// Stamps records as a local write would, outside a page's application.
    async fn stamp_all<C: ReplicaConnection>(
        &self,
        names: &[(RecordName, bool)],
        connection: &mut C,
    ) -> anyhow::Result<()>;
    /// Forgets a record's version, as a key a join renames leaves it.
    async fn forget_record<C: ReplicaConnection>(
        &self,
        name: &RecordName,
        connection: &mut C,
    ) -> anyhow::Result<()>;
    /// Advances this box's clock past a reading it received.
    async fn receive_clock<C: ReplicaConnection>(
        &self,
        received: ReplicaHlc,
        connection: &mut C,
    ) -> anyhow::Result<()>;
    /// The last place in this box's change sequence.
    async fn sync_rev<C: ReplicaConnection>(
        &self,
        connection: &mut C,
    ) -> anyhow::Result<ReplicaSyncRevision>;
    async fn peers<C: ReplicaConnection>(
        &self,
        connection: &mut C,
    ) -> anyhow::Result<Vec<ReplicaPeer>>;
    /// Starts replicating `peer`, pulling its records from the start; joining it again keeps its
    /// cursor.
    async fn join_peer<C: ReplicaConnection>(
        &self,
        peer: &MachineName,
        now: ReplicaWallTime,
        connection: &mut C,
    ) -> anyhow::Result<()>;
    /// Stops replicating `peer`; returns whether this box had joined it.
    async fn leave_peer<C: ReplicaConnection>(
        &self,
        peer: &MachineName,
        connection: &mut C,
    ) -> anyhow::Result<bool>;
    /// Moves `peer`'s cursor, unless this box left it meanwhile; returns whether it holds
    /// `peer`.
    async fn put_peer_cursor<C: ReplicaConnection>(
        &self,
        peer: &MachineName,
        cursor: ReplicaCursor,
        now: ReplicaWallTime,
        connection: &mut C,
    ) -> anyhow::Result<bool>;
    /// Keeps a record that cannot apply yet, as it arrived, replacing what it parked for the
    /// same record.
    async fn park<C: ReplicaConnection>(
        &self,
        record: &ParkedRecord,
        now: ReplicaWallTime,
        connection: &mut C,
    ) -> anyhow::Result<()>;
    /// The records parked here, oldest first.
    async fn parked<C: ReplicaConnection>(
        &self,
        connection: &mut C,
    ) -> anyhow::Result<Vec<ParkedRecord>>;
    async fn unpark<C: ReplicaConnection>(
        &self,
        name: &RecordName,
        connection: &mut C,
    ) -> anyhow::Result<()>;
}

/// What the copy of a join loses and keeps of one kind, each record by what names it to the
/// user.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct JoinKindReport {
    /// Records only the copy holds, which it deletes.
    pub deleted: Vec<String>,
    /// Records the copy holds differently, whose values it replaces.
    pub replaced: Vec<String>,
    /// Records of a union kind only the copy holds, which both boxes keep.
    pub kept: Vec<String>,
}

/// A copy's record that names what one of the source's names under another key, which it takes.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct RecordKeyRename {
    pub kind: RecordKindName,
    pub held: RecordKey,
    pub taken: RecordKey,
}

/// A module's matching of a join's two workspaces.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ModuleJoinMatch {
    /// The copy's records that name what the source holds under other keys.
    pub renames: Vec<RecordKeyRename>,
    /// The copy's records whose values differ from the source's once renamed, by kind.
    pub replaced: BTreeMap<RecordKindName, Vec<RecordName>>,
    /// What names each of the copy's live records to the user, for the report; a record it
    /// does not name reads by its key.
    pub labels: BTreeMap<RecordName, String>,
    /// The copy's records that change without being deleted or replaced as a whole but drop
    /// entries, such as a list losing items, which the report names.
    pub losses: BTreeMap<RecordName, Vec<String>>,
    /// The copy's records the report leaves out when deleted with nothing lost, such as an
    /// owner's emptied list.
    pub quiet_deletions: Vec<RecordName>,
}

/// The kinds a module registers, which the layer orders, matches, and merges by.
pub trait RecordKinds: Send + Sync + 'static {
    /// What applying a record changed beyond itself, which the module's clients follow.
    type Applied: Send + std::fmt::Debug;

    /// The kinds, in the order a page applies their values: a record's references point only to
    /// kinds before it.
    fn kinds(&self) -> &[RecordKindSpec];

    /// Matches the copy's records of a join to the source's, by what names them on each box.
    fn match_join(
        &self,
        source: &[RecordEnvelope],
        copy: &[RecordEnvelope],
    ) -> anyhow::Result<ModuleJoinMatch>;
}

/// How a module reads its records.
#[allow(async_fn_in_trait)]
pub trait RecordKindReads<C>: RecordKinds {
    /// Every live record of the module's kinds.
    async fn live_records(&self, connection: &mut C) -> anyhow::Result<Vec<RecordName>>;
    /// The value `name` holds now, or none when its aggregate does not exist.
    async fn read(
        &self,
        name: &RecordName,
        connection: &mut C,
    ) -> anyhow::Result<Option<EncodedRecordValue>>;
}

/// How a module writes its records within the layer's transaction.
#[allow(async_fn_in_trait)]
pub trait RecordKindWrites<T>: RecordKinds {
    /// Writes a record's value, or deletes its aggregate for a tombstone, refusing with why it
    /// cannot apply yet. A value the module cannot decode refuses as unreadable. The records a
    /// deletion changes beyond its own take `version` unless they hold a later one; without one
    /// they take a new version of this box.
    async fn apply(
        &self,
        name: &RecordName,
        value: Option<&EncodedRecordValue>,
        version: Option<&ReplicaVersion>,
        tx: &mut T,
    ) -> anyhow::Result<Result<Self::Applied, ReplicaApplyRefusal>>;
    /// Gives the record held under `rename.held` the key `rename.taken` in the module's
    /// tables, as adopting a peer's identities does.
    async fn rename_key(&self, rename: &RecordKeyRename, tx: &mut T) -> anyhow::Result<()>;
    /// Prepares the module's tables for taking a peer's workspace whole, such as emptying lists
    /// whose entries move between owners on the way.
    async fn prepare_adoption(&self, tx: &mut T) -> anyhow::Result<()>;
}
