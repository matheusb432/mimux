use anyhow::Context as _;
use mimux_models::workspace::{
    WorkspaceLiveRecord, WorkspaceRecordId, WorkspaceRecordKind, WorkspaceRecordValue,
    match_live_identities,
};
use sqlx::SqliteConnection;

use super::list_shared_workspace_records;
use crate::database;

#[derive(Debug)]
pub struct KeepWorkspaceSharedIds {
    /// The records of the workspace an import replaces, from
    /// [`list_shared_workspace_records`].
    pub replaced: Vec<(WorkspaceRecordId, WorkspaceRecordValue)>,
}

#[derive(Debug, Eq, PartialEq)]
pub struct KeptWorkspaceSharedIds {
    /// The imported records that took a replaced record's shared ID.
    pub renamed: usize,
}

/// Renames each of the imported workspace's records that matches a replaced one, as a join would
/// match them, to the replaced record's shared ID, so that the import updates that record on
/// every joined box instead of deleting it and creating another.
#[cqrsy::command]
pub async fn execute(
    command: KeepWorkspaceSharedIds,
    imported: &mut SqliteConnection,
) -> anyhow::Result<KeptWorkspaceSharedIds> {
    let mut transaction = database::begin_write(imported)
        .await
        .context("starting to keep the replaced records' shared IDs")?;
    let imported_records = list_shared_workspace_records::read(&mut transaction).await?;
    let identities = match_live_identities(&live(&command.replaced), &live(&imported_records));
    // Matching pairs each replaced ID once and never with one an imported record holds, so no
    // rename takes an ID another imported record still holds.
    for ((kind, imported_id), replaced_id) in &identities {
        sqlx::query(rename_statement(*kind)?)
            .bind(imported_id.as_str())
            .bind(replaced_id.as_str())
            .execute(&mut *transaction)
            .await
            .with_context(|| format!("renaming an imported {}", kind.as_str()))?;
    }
    transaction
        .commit()
        .await
        .context("committing the kept shared IDs")?;
    Ok(KeptWorkspaceSharedIds {
        renamed: identities.len(),
    })
}

fn live(records: &[(WorkspaceRecordId, WorkspaceRecordValue)]) -> Vec<WorkspaceLiveRecord<'_>> {
    records.iter().map(|(id, value)| (id, value)).collect()
}

fn rename_statement(kind: WorkspaceRecordKind) -> anyhow::Result<&'static str> {
    Ok(match kind {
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
        WorkspaceRecordKind::Profile => "UPDATE profile SET shared_id = ?2 WHERE shared_id = ?1",
        other => anyhow::bail!("{} records carry no shared ID", other.as_str()),
    })
}
