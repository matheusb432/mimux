//! Core's SQL shared by its record kinds: the live records the database holds.

use anyhow::Context as _;
use mimux_models::workspace::{WorkspaceRecordId, WorkspaceRecordKind};

/// Every live aggregate's kind and key, as the replica store names them.
macro_rules! live_records {
    () => {
        "SELECT 'core.terminal_action', shared_id FROM terminal_action WHERE shared_id IS NOT NULL \
         UNION ALL SELECT 'core.terminal_built_in_action', built_in_action FROM terminal_action_built_in \
         UNION ALL SELECT 'core.terminal_widget_control', widget FROM terminal_control \
             WHERE widget IS NOT NULL \
         UNION ALL SELECT 'core.terminal_keybar', shared_id FROM terminal_keybar \
             WHERE shared_id IS NOT NULL \
         UNION ALL SELECT 'core.cmd_palette_menu', shared_id FROM cmd_palette_menu \
             WHERE shared_id IS NOT NULL \
         UNION ALL SELECT 'core.terminal_controls', shared_id FROM terminal_controls \
             WHERE shared_id IS NOT NULL \
         UNION ALL SELECT 'core.terminal_layout', shared_id FROM terminal_layout \
             WHERE shared_id IS NOT NULL \
         UNION ALL SELECT 'core.system_settings', '' FROM system_settings \
         UNION ALL SELECT 'core.terminal_tool_layout', terminal_tool FROM terminal_tool_layout \
         UNION ALL SELECT 'core.project', project_id FROM project \
         UNION ALL SELECT 'core.project_tabs', project_id FROM project \
         UNION ALL SELECT 'core.profile', shared_id FROM profile WHERE shared_id IS NOT NULL \
         UNION ALL SELECT 'core.profile_order', '' \
         UNION ALL SELECT 'core.profile_projects', shared_id FROM profile WHERE shared_id IS NOT NULL \
         UNION ALL SELECT 'core.paired_device', device_id FROM paired_device \
         UNION ALL SELECT 'core.paired_device_passcode', device_id FROM paired_device_passcode"
    };
}
pub(crate) use live_records;

pub(crate) fn decode_record_id(kind: &str, key: &str) -> anyhow::Result<WorkspaceRecordId> {
    let kind = WorkspaceRecordKind::parse(kind)
        .with_context(|| format!("decoding a stored workspace record kind {kind}"))?;
    WorkspaceRecordId::try_from_parts(kind, key)
        .with_context(|| format!("decoding a stored {} key", kind.as_str()))
}
