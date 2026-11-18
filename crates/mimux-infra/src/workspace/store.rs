//! Core's tables within the replica layer's transaction: applying a record's value through
//! [`super::apply`], and stamping the records a write changes beyond its own.

use anyhow::Context as _;
use mimux_application::workspace::workspace_store::{WorkspaceApplied, WorkspaceStore};
use mimux_models::workspace::{
    SharedId, WorkspaceRecordId, WorkspaceRecordKind, WorkspaceRecordValue,
};
use mimux_replica_models::{ReplicaApplyRefusal, ReplicaVersion};
use sqlx::SqliteConnection;

use crate::app_db::SqliteAppDbTransaction;

pub struct SqliteWorkspaceStore;

/// Stamps a record, live or deleted, as a local write would, also while the transaction applies
/// a page.
pub(super) async fn stamp_record(
    connection: &mut SqliteConnection,
    id: &WorkspaceRecordId,
    deleted: bool,
) -> anyhow::Result<()> {
    let applying: bool = sqlx::query_scalar("SELECT applying = 1 FROM replica_store")
        .fetch_one(&mut *connection)
        .await
        .context("reading whether a page applies")?;
    sqlx::query("UPDATE replica_store SET applying = 0")
        .execute(&mut *connection)
        .await
        .context("letting a local stamp through")?;
    sqlx::query("INSERT INTO replica_touch (kind, key, deleted) VALUES (?1, ?2, ?3)")
        .bind(id.kind().as_str())
        .bind(id.key())
        .bind(deleted)
        .execute(&mut *connection)
        .await
        .context("stamping a workspace record")?;
    sqlx::query("UPDATE replica_store SET applying = ?1")
        .bind(applying)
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
    version: &ReplicaVersion,
) -> anyhow::Result<()> {
    sqlx::query("UPDATE replica_store SET sync_rev = sync_rev + 1")
        .execute(&mut *connection)
        .await
        .context("advancing the replica change sequence")?;
    // Each SET expression reads the row as it was, so both compare against the held version.
    sqlx::query(
        "INSERT INTO replica_record \
         (kind, key, version_hlc, version_machine, sync_rev, deleted) \
         SELECT ?1, ?2, ?3, ?4, sync_rev, 0 FROM replica_store WHERE true \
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
    async fn apply(
        &self,
        id: &WorkspaceRecordId,
        value: Option<&WorkspaceRecordValue>,
        version: Option<&ReplicaVersion>,
        tx: &mut SqliteAppDbTransaction,
    ) -> anyhow::Result<Result<WorkspaceApplied, ReplicaApplyRefusal>> {
        super::apply::apply(id, value, version, tx).await
    }

    async fn clear_project_tabs(&self, tx: &mut SqliteAppDbTransaction) -> anyhow::Result<()> {
        sqlx::query("DELETE FROM project_terminal_tab")
            .execute(tx.connection())
            .await
            .context("emptying the saved tabs an adoption replaces")?;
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
        sqlx::query(statement)
            .bind(held.as_str())
            .bind(taken.as_str())
            .execute(tx.connection())
            .await
            .with_context(|| format!("renaming a {}", kind.as_str()))?;
        Ok(())
    }
}
