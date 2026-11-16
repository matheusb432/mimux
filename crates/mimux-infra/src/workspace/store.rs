//! The workspace store within a write transaction: record versions, the clock, peers' cursors,
//! parked records, and applying a record's value through [`super::apply`].

use anyhow::Context as _;
use mimux_application::workspace::workspace_store::{
    WorkspaceApplied, WorkspaceApplyRefusal, WorkspaceStore,
};
use mimux_models::{
    MachineName,
    workspace::{
        EncodedWorkspaceRecord, SharedId, WorkspaceCursor, WorkspaceHlc, WorkspaceRecordId,
        WorkspaceRecordKind, WorkspaceRecordValue, WorkspaceSyncRevision, WorkspaceVersion,
    },
};
use sqlx::{Row as _, SqliteConnection};

use crate::app_db::SqliteAppDbTransaction;

pub struct SqliteWorkspaceStore;

/// Stamps a record, live or deleted, as a local write would, while the transaction otherwise
/// applies a page.
pub(super) async fn stamp_record(
    connection: &mut SqliteConnection,
    id: &WorkspaceRecordId,
    deleted: bool,
) -> anyhow::Result<()> {
    sqlx::query("UPDATE workspace_store SET applying = 0")
        .execute(&mut *connection)
        .await
        .context("letting a local stamp through")?;
    sqlx::query("INSERT INTO workspace_touch (kind, key, deleted) VALUES (?1, ?2, ?3)")
        .bind(id.kind().as_str())
        .bind(id.key())
        .bind(deleted)
        .execute(&mut *connection)
        .await
        .context("stamping a workspace record")?;
    sqlx::query("UPDATE workspace_store SET applying = 1")
        .execute(connection)
        .await
        .context("resuming a page's application")?;
    Ok(())
}

/// Gives a live record `version` at the next place in the change sequence, unless it holds a
/// later one, which it keeps while it moves to that place, so peers read it again.
pub(super) async fn stamp_record_at(
    connection: &mut SqliteConnection,
    id: &WorkspaceRecordId,
    version: &WorkspaceVersion,
) -> anyhow::Result<()> {
    sqlx::query("UPDATE workspace_store SET sync_rev = sync_rev + 1")
        .execute(&mut *connection)
        .await
        .context("advancing the workspace change sequence")?;
    // Each SET expression reads the row as it was, so both compare against the held version.
    sqlx::query(
        "INSERT INTO workspace_record \
         (kind, key, version_hlc, version_machine, sync_rev, deleted) \
         SELECT ?1, ?2, ?3, ?4, sync_rev, 0 FROM workspace_store WHERE true \
         ON CONFLICT (kind, key) DO UPDATE SET \
             version_hlc = CASE WHEN (excluded.version_hlc, excluded.version_machine) \
                 > (version_hlc, version_machine) THEN excluded.version_hlc ELSE version_hlc END, \
             version_machine = CASE WHEN (excluded.version_hlc, excluded.version_machine) \
                 > (version_hlc, version_machine) \
                 THEN excluded.version_machine ELSE version_machine END, \
             sync_rev = excluded.sync_rev, \
             deleted = 0",
    )
    .bind(id.kind().as_str())
    .bind(id.key())
    .bind(version.hlc.get())
    .bind(version.machine.as_ref())
    .execute(connection)
    .await
    .context("stamping a workspace record at a peer's version")?;
    Ok(())
}

impl WorkspaceStore<SqliteAppDbTransaction> for SqliteWorkspaceStore {
    async fn begin_applying(&self, tx: &mut SqliteAppDbTransaction) -> anyhow::Result<()> {
        sqlx::query("UPDATE workspace_store SET applying = 1")
            .execute(tx.connection())
            .await
            .context("starting a page's application")?;
        Ok(())
    }

    async fn end_applying(&self, tx: &mut SqliteAppDbTransaction) -> anyhow::Result<()> {
        sqlx::query("UPDATE workspace_store SET applying = 0")
            .execute(tx.connection())
            .await
            .context("ending a page's application")?;
        Ok(())
    }

    async fn record_version(
        &self,
        id: &WorkspaceRecordId,
        tx: &mut SqliteAppDbTransaction,
    ) -> anyhow::Result<Option<WorkspaceVersion>> {
        let row = sqlx::query(
            "SELECT version_hlc, version_machine FROM workspace_record \
             WHERE kind = ?1 AND key = ?2",
        )
        .bind(id.kind().as_str())
        .bind(id.key())
        .fetch_optional(tx.connection())
        .await
        .context("reading a workspace record's version")?;
        row.map(|row| {
            Ok(WorkspaceVersion {
                hlc: WorkspaceHlc::new(row.try_get("version_hlc")?),
                machine: MachineName::try_new(row.try_get("version_machine")?)
                    .context("decoding a record's version machine")?,
            })
        })
        .transpose()
    }

    async fn put_record_version(
        &self,
        id: &WorkspaceRecordId,
        version: &WorkspaceVersion,
        deleted: bool,
        tx: &mut SqliteAppDbTransaction,
    ) -> anyhow::Result<()> {
        let connection = tx.connection();
        sqlx::query("UPDATE workspace_store SET sync_rev = sync_rev + 1")
            .execute(&mut *connection)
            .await
            .context("advancing the workspace change sequence")?;
        sqlx::query(
            "INSERT INTO workspace_record \
             (kind, key, version_hlc, version_machine, sync_rev, deleted) \
             SELECT ?1, ?2, ?3, ?4, sync_rev, ?5 FROM workspace_store WHERE true \
             ON CONFLICT (kind, key) DO UPDATE SET \
                 version_hlc = excluded.version_hlc, \
                 version_machine = excluded.version_machine, \
                 sync_rev = excluded.sync_rev, \
                 deleted = excluded.deleted",
        )
        .bind(id.kind().as_str())
        .bind(id.key())
        .bind(version.hlc.get())
        .bind(version.machine.as_ref())
        .bind(deleted)
        .execute(connection)
        .await
        .context("storing a workspace record's version")?;
        Ok(())
    }

    async fn stamp(
        &self,
        id: &WorkspaceRecordId,
        tx: &mut SqliteAppDbTransaction,
    ) -> anyhow::Result<()> {
        stamp_record(tx.connection(), id, false).await
    }

    async fn stamp_deleted(
        &self,
        id: &WorkspaceRecordId,
        tx: &mut SqliteAppDbTransaction,
    ) -> anyhow::Result<()> {
        stamp_record(tx.connection(), id, true).await
    }

    async fn clear_project_tabs(&self, tx: &mut SqliteAppDbTransaction) -> anyhow::Result<()> {
        sqlx::query("DELETE FROM project_terminal_tab")
            .execute(tx.connection())
            .await
            .context("emptying the saved tabs an adoption replaces")?;
        Ok(())
    }

    async fn receive_clock(
        &self,
        received: WorkspaceHlc,
        tx: &mut SqliteAppDbTransaction,
    ) -> anyhow::Result<()> {
        sqlx::query("UPDATE workspace_store SET clock_hlc = max(clock_hlc, ?1)")
            .bind(received.get())
            .execute(tx.connection())
            .await
            .context("advancing the workspace clock")?;
        Ok(())
    }

    async fn apply(
        &self,
        id: &WorkspaceRecordId,
        value: Option<&WorkspaceRecordValue>,
        version: Option<&WorkspaceVersion>,
        tx: &mut SqliteAppDbTransaction,
    ) -> anyhow::Result<Result<WorkspaceApplied, WorkspaceApplyRefusal>> {
        super::apply::apply(id, value, version, tx).await
    }

    async fn put_peer_cursor(
        &self,
        peer: &MachineName,
        cursor: WorkspaceCursor,
        now_unix_millis: i64,
        tx: &mut SqliteAppDbTransaction,
    ) -> anyhow::Result<bool> {
        let updated = sqlx::query(
            "UPDATE workspace_peer SET incarnation = ?2, sync_rev = ?3, synced_at = ?4 \
             WHERE peer_machine = ?1",
        )
        .bind(peer.as_ref())
        .bind(i64::from_ne_bytes(cursor.incarnation.get().to_ne_bytes()))
        .bind(i64::try_from(cursor.sync_rev.get()).context("encoding a peer's cursor")?)
        .bind(now_unix_millis)
        .execute(tx.connection())
        .await
        .context("storing a workspace peer's cursor")?
        .rows_affected();
        Ok(updated == 1)
    }

    async fn park(
        &self,
        record: &EncodedWorkspaceRecord,
        reason: &str,
        now_unix_millis: i64,
        tx: &mut SqliteAppDbTransaction,
    ) -> anyhow::Result<()> {
        sqlx::query(
            "INSERT INTO workspace_parked \
             (kind, key, version_hlc, version_machine, record, reason, parked_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7) \
             ON CONFLICT (kind, key) DO UPDATE SET \
                 version_hlc = excluded.version_hlc, \
                 version_machine = excluded.version_machine, \
                 record = excluded.record, \
                 reason = excluded.reason, \
                 parked_at = excluded.parked_at",
        )
        .bind(&record.kind)
        .bind(&record.key)
        .bind(record.version.hlc.get())
        .bind(record.version.machine.as_ref())
        .bind(&record.encoded)
        .bind(reason)
        .bind(now_unix_millis)
        .execute(tx.connection())
        .await
        .context("parking a workspace record")?;
        Ok(())
    }

    async fn parked(&self, tx: &mut SqliteAppDbTransaction) -> anyhow::Result<Vec<Vec<u8>>> {
        sqlx::query_scalar("SELECT record FROM workspace_parked ORDER BY parked_at, kind, key")
            .fetch_all(tx.connection())
            .await
            .context("reading parked workspace records")
    }

    async fn unpark(
        &self,
        id: &WorkspaceRecordId,
        tx: &mut SqliteAppDbTransaction,
    ) -> anyhow::Result<()> {
        sqlx::query("DELETE FROM workspace_parked WHERE kind = ?1 AND key = ?2")
            .bind(id.kind().as_str())
            .bind(id.key())
            .execute(tx.connection())
            .await
            .context("unparking a workspace record")?;
        Ok(())
    }

    async fn rename_shared_id(
        &self,
        kind: WorkspaceRecordKind,
        held: &SharedId,
        taken: &SharedId,
        tx: &mut SqliteAppDbTransaction,
    ) -> anyhow::Result<()> {
        let statement = match kind {
            WorkspaceRecordKind::TerminalAction => {
                "UPDATE terminal_action SET shared_id = ?2 WHERE shared_id = ?1"
            }
            WorkspaceRecordKind::TerminalKeybar => {
                "UPDATE terminal_keybar SET shared_id = ?2 WHERE shared_id = ?1"
            }
            WorkspaceRecordKind::CmdPaletteMenu => {
                "UPDATE cmd_palette_menu SET shared_id = ?2 WHERE shared_id = ?1"
            }
            WorkspaceRecordKind::TerminalControls => {
                "UPDATE terminal_controls SET shared_id = ?2 WHERE shared_id = ?1"
            }
            WorkspaceRecordKind::TerminalLayout => {
                "UPDATE terminal_layout SET shared_id = ?2 WHERE shared_id = ?1"
            }
            WorkspaceRecordKind::Profile => {
                "UPDATE profile SET shared_id = ?2 WHERE shared_id = ?1"
            }
            other => anyhow::bail!("{} records carry no shared ID", other.as_str()),
        };
        let connection = tx.connection();
        sqlx::query(statement)
            .bind(held.as_str())
            .bind(taken.as_str())
            .execute(&mut *connection)
            .await
            .with_context(|| format!("renaming a {}", kind.as_str()))?;
        let kinds: &[WorkspaceRecordKind] = if kind == WorkspaceRecordKind::Profile {
            &[
                WorkspaceRecordKind::Profile,
                WorkspaceRecordKind::ProfileProjects,
            ]
        } else {
            &[kind]
        };
        for kind in kinds {
            sqlx::query("DELETE FROM workspace_record WHERE kind = ?1 AND key = ?2")
                .bind(kind.as_str())
                .bind(held.as_str())
                .execute(&mut *connection)
                .await
                .context("forgetting a renamed record's version")?;
        }
        Ok(())
    }

    async fn join_peer(
        &self,
        peer: &MachineName,
        now_unix_millis: i64,
        tx: &mut SqliteAppDbTransaction,
    ) -> anyhow::Result<()> {
        sqlx::query(
            "INSERT INTO workspace_peer (peer_machine, sync_rev, joined_at) VALUES (?1, 0, ?2) \
             ON CONFLICT (peer_machine) DO NOTHING",
        )
        .bind(peer.as_ref())
        .bind(now_unix_millis)
        .execute(tx.connection())
        .await
        .context("joining a workspace peer")?;
        Ok(())
    }

    async fn sync_rev(
        &self,
        tx: &mut SqliteAppDbTransaction,
    ) -> anyhow::Result<WorkspaceSyncRevision> {
        let sync_rev: i64 = sqlx::query_scalar("SELECT sync_rev FROM workspace_store")
            .fetch_one(tx.connection())
            .await
            .context("reading the workspace change sequence")?;
        Ok(WorkspaceSyncRevision::new(
            u64::try_from(sync_rev).context("decoding the workspace change sequence")?,
        ))
    }
}
