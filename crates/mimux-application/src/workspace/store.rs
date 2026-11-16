//! The workspace store's SQL shared by its operations: its identity, record versions, and the
//! live records the database holds.

use anyhow::Context as _;
use mimux_models::{
    MachineName,
    workspace::{
        WorkspaceAnnouncement, WorkspaceRecordId, WorkspaceRecordKind, WorkspaceStoreIncarnation,
        WorkspaceSyncRevision,
    },
};
use sqlx::Row as _;

/// Every live aggregate's kind and key, as `workspace_record` names them.
macro_rules! live_records {
    () => {
        "SELECT 'terminal_action', shared_id FROM terminal_action WHERE shared_id IS NOT NULL \
         UNION ALL SELECT 'terminal_built_in_action', built_in_action FROM terminal_action_built_in \
         UNION ALL SELECT 'terminal_widget_control', widget FROM terminal_control \
             WHERE widget IS NOT NULL \
         UNION ALL SELECT 'terminal_keybar', shared_id FROM terminal_keybar \
             WHERE shared_id IS NOT NULL \
         UNION ALL SELECT 'cmd_palette_menu', shared_id FROM cmd_palette_menu \
             WHERE shared_id IS NOT NULL \
         UNION ALL SELECT 'terminal_controls', shared_id FROM terminal_controls \
             WHERE shared_id IS NOT NULL \
         UNION ALL SELECT 'terminal_layout', shared_id FROM terminal_layout \
             WHERE shared_id IS NOT NULL \
         UNION ALL SELECT 'system_settings', '' FROM system_settings \
         UNION ALL SELECT 'project', project_id FROM project \
         UNION ALL SELECT 'project_tabs', project_id FROM project \
         UNION ALL SELECT 'profile', shared_id FROM profile WHERE shared_id IS NOT NULL \
         UNION ALL SELECT 'profile_order', '' \
         UNION ALL SELECT 'profile_projects', shared_id FROM profile WHERE shared_id IS NOT NULL \
         UNION ALL SELECT 'paired_device', device_id FROM paired_device"
    };
}
pub(crate) use live_records;

/// A box's store as its peers see it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WorkspaceStoreIdentity {
    pub machine: MachineName,
    pub incarnation: WorkspaceStoreIncarnation,
    pub sync_rev: WorkspaceSyncRevision,
}

impl WorkspaceStoreIdentity {
    #[must_use]
    pub fn announcement(&self) -> WorkspaceAnnouncement {
        WorkspaceAnnouncement {
            machine: self.machine.clone(),
            incarnation: self.incarnation,
            sync_rev: self.sync_rev,
        }
    }
}

/// SQLite stores integers signed, so an incarnation keeps its bits as an `i64`.
pub(crate) const fn encode_incarnation(incarnation: WorkspaceStoreIncarnation) -> i64 {
    i64::from_ne_bytes(incarnation.get().to_ne_bytes())
}

pub(crate) const fn decode_incarnation(stored: i64) -> WorkspaceStoreIncarnation {
    WorkspaceStoreIncarnation::new(u64::from_ne_bytes(stored.to_ne_bytes()))
}

pub(crate) fn decode_sync_rev(stored: i64) -> anyhow::Result<WorkspaceSyncRevision> {
    u64::try_from(stored)
        .map(WorkspaceSyncRevision::new)
        .context("decoding a stored workspace sync revision")
}

pub(crate) async fn identity(
    connection: &mut sqlx::SqliteConnection,
) -> anyhow::Result<Option<WorkspaceStoreIdentity>> {
    let row = sqlx::query(
        "SELECT local_machine.name, workspace_store.incarnation, workspace_store.sync_rev \
         FROM workspace_store, local_machine",
    )
    .fetch_optional(connection)
    .await
    .context("reading the workspace store's identity")?;
    row.map(|row| {
        Ok(WorkspaceStoreIdentity {
            machine: MachineName::try_new(row.try_get("name")?)
                .context("decoding this machine's recorded name")?,
            incarnation: decode_incarnation(row.try_get("incarnation")?),
            sync_rev: decode_sync_rev(row.try_get("sync_rev")?)?,
        })
    })
    .transpose()
}

pub(crate) fn encode_sync_rev(sync_rev: WorkspaceSyncRevision) -> anyhow::Result<i64> {
    i64::try_from(sync_rev.get()).context("encoding a workspace sync revision")
}

pub(crate) fn decode_record_id(kind: &str, key: &str) -> anyhow::Result<WorkspaceRecordId> {
    let kind = WorkspaceRecordKind::parse(kind)
        .with_context(|| format!("decoding a stored workspace record kind {kind}"))?;
    WorkspaceRecordId::try_from_parts(kind, key)
        .with_context(|| format!("decoding a stored {} key", kind.as_str()))
}
