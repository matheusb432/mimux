use anyhow::Context as _;
use mimux_models::workspace::{WorkspaceStoreIncarnation, WorkspaceSyncRevision};

use super::store::{self, WorkspaceStoreIdentity, live_records};
use crate::database;

/// A live record to stamp: every one but a paired device, which the target of an import keeps,
/// when an import replaced the workspace; else those without a current version.
macro_rules! stale_live_records {
    () => {
        "((SELECT restamp FROM workspace_store) = 1 AND live.kind <> 'paired_device') \
         OR NOT EXISTS ( \
             SELECT 1 FROM workspace_record AS record \
             WHERE record.kind = live.kind AND record.key = live.key AND record.deleted = 0 \
         )"
    };
}

/// A recorded key whose aggregate is gone.
macro_rules! gone_records {
    () => {
        "record.deleted = 0 AND NOT EXISTS ( \
             SELECT 1 FROM live WHERE live.kind = record.kind AND live.key = record.key \
         )"
    };
}

#[derive(Debug)]
pub struct OpenWorkspaceStore {
    /// The incarnation a store that starts another life takes.
    pub fresh_incarnation: WorkspaceStoreIncarnation,
}

#[derive(Debug, Eq, PartialEq)]
pub struct OpenedWorkspaceStore {
    pub identity: WorkspaceStoreIdentity,
    /// The live records that had no current version and took one.
    pub records_stamped: i64,
    /// The records whose aggregate no longer exists and became tombstones.
    pub records_tombstoned: i64,
}

/// Opens the workspace store once this machine's name is recorded: starts it when the database
/// has none, then stamps every live record without a current version, or every live record but
/// paired devices when an import replaced the workspace, and tombstones every recorded key whose
/// aggregate is gone. The triggers keep records current afterwards; this covers the first start,
/// imports, and anything written while the triggers were inert.
#[cqrsy::command]
pub async fn execute(
    command: OpenWorkspaceStore,
    connection: &mut sqlx::SqliteConnection,
) -> anyhow::Result<OpenedWorkspaceStore> {
    let mut transaction = database::begin_write(connection)
        .await
        .context("starting the workspace store's opening")?;
    let local_machine_named =
        sqlx::query_scalar::<_, bool>("SELECT EXISTS(SELECT 1 FROM local_machine)")
            .fetch_one(&mut *transaction)
            .await
            .context("checking this machine's recorded name")?;
    anyhow::ensure!(
        local_machine_named,
        "the workspace store opens only once this machine's name is recorded"
    );
    sqlx::query(
        "INSERT INTO workspace_store (workspace_store_id, incarnation, sync_rev, clock_hlc) \
         SELECT 1, ?1, \
             ifnull((SELECT max(sync_rev) FROM workspace_record), 0), \
             ifnull((SELECT max(version_hlc) FROM workspace_record), 0) \
         WHERE NOT EXISTS (SELECT 1 FROM workspace_store)",
    )
    .bind(store::encode_incarnation(command.fresh_incarnation))
    .execute(&mut *transaction)
    .await
    .context("starting the workspace store")?;
    let records_stamped = sqlx::query_scalar::<_, i64>(concat!(
        "WITH live (kind, key) AS (",
        live_records!(),
        ") SELECT count(*) FROM live WHERE ",
        stale_live_records!()
    ))
    .fetch_one(&mut *transaction)
    .await
    .context("counting live workspace records to stamp")?;
    sqlx::query(concat!(
        "WITH live (kind, key) AS (",
        live_records!(),
        ") INSERT INTO workspace_touch (kind, key, deleted) SELECT kind, key, 0 FROM live WHERE ",
        stale_live_records!()
    ))
    .execute(&mut *transaction)
    .await
    .context("stamping live workspace records")?;
    let records_tombstoned = sqlx::query_scalar::<_, i64>(concat!(
        "WITH live (kind, key) AS (",
        live_records!(),
        ") SELECT count(*) FROM workspace_record AS record WHERE ",
        gone_records!()
    ))
    .fetch_one(&mut *transaction)
    .await
    .context("counting workspace records whose aggregate is gone")?;
    sqlx::query(concat!(
        "WITH live (kind, key) AS (",
        live_records!(),
        ") INSERT INTO workspace_touch (kind, key, deleted) \
         SELECT kind, key, 1 FROM workspace_record AS record WHERE ",
        gone_records!()
    ))
    .execute(&mut *transaction)
    .await
    .context("tombstoning workspace records whose aggregate is gone")?;
    sqlx::query("UPDATE workspace_store SET restamp = 0 WHERE restamp = 1")
        .execute(&mut *transaction)
        .await
        .context("clearing the workspace store's restamp mark")?;
    let identity = store::identity(&mut transaction)
        .await?
        .context("the workspace store disappeared while opening")?;
    transaction
        .commit()
        .await
        .context("committing the workspace store's opening")?;
    Ok(OpenedWorkspaceStore {
        identity,
        records_stamped,
        records_tombstoned,
    })
}

impl OpenedWorkspaceStore {
    #[must_use]
    pub const fn sync_rev(&self) -> WorkspaceSyncRevision {
        self.identity.sync_rev
    }
}
