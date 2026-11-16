use anyhow::Context as _;
use mimux_models::{
    connections::PairedDeviceId,
    workspace::{PairedDeviceValue, WorkspaceRecordId, WorkspaceRecordValue},
};

use super::workspace_store::{WorkspaceApplied, WorkspaceApplyRefusal, WorkspaceStore};
use crate::ports::app_db::{AppDb, AppDbTransaction};

#[derive(Debug)]
pub struct AddWorkspaceDevices {
    /// The paired devices only the other box holds, as joining finds them.
    pub devices: Vec<(PairedDeviceId, PairedDeviceValue)>,
    /// Adds the devices only to find what this box refuses, then undoes them.
    pub rehearse: bool,
}

#[derive(Debug, Default)]
pub struct AddedWorkspaceDevices {
    pub applied: Vec<WorkspaceApplied>,
    /// The devices this box refused, such as one whose credential another device here holds.
    pub refused: Vec<(WorkspaceRecordId, WorkspaceApplyRefusal)>,
    /// Whether the devices stand: none was refused and this was no rehearsal.
    pub committed: bool,
}

/// Adds the other box's paired devices to this box as local edits, each stamped with a new
/// version of this box, so a phone paired with either box works on both once they join. The
/// devices stand together or not at all: when this box refuses any, or the call only rehearses,
/// every one is undone and the refusals are reported.
#[cqrsy::command]
pub async fn execute(
    command: AddWorkspaceDevices,
    db: &impl AppDb,
) -> anyhow::Result<AddedWorkspaceDevices> {
    let store = db.workspace();
    let mut tx = db
        .begin_write()
        .await
        .context("starting to add the other box's devices")?;
    let mut result = AddedWorkspaceDevices::default();
    for (device, value) in command.devices {
        let id = WorkspaceRecordId::PairedDevice(device);
        let value = WorkspaceRecordValue::PairedDevice(value);
        tx.savepoint().await?;
        match store.apply(&id, Some(&value), None, &mut tx).await {
            Ok(Ok(applied)) => {
                tx.release_savepoint().await?;
                result.applied.push(applied);
            }
            Ok(Err(refusal)) => {
                tx.rollback_to_savepoint().await?;
                result.refused.push((id, refusal));
            }
            Err(error) => {
                tx.rollback_to_savepoint().await?;
                return Err(error.context(format!("adding {id}")));
            }
        }
    }
    if command.rehearse || !result.refused.is_empty() {
        tx.rollback().await.context("undoing the added devices")?;
        return Ok(result);
    }
    tx.commit().await.context("committing the added devices")?;
    result.committed = true;
    Ok(result)
}
