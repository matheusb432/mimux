use anyhow::Context as _;
use mimux_models::{
    SetField,
    terminal_controls::{TerminalControlsChanges, TerminalControlsId, TerminalControlsRevision},
};

use super::{TerminalControlsError, require_revision, write_error, write_variants};

#[derive(Debug)]
pub struct UpdateTerminalControls {
    pub id: TerminalControlsId,
    pub expected_revision: TerminalControlsRevision,
    pub changes: TerminalControlsChanges,
}
#[cqrsy::command]
pub async fn execute(
    command: UpdateTerminalControls,
    connection: &mut sqlx::SqliteConnection,
) -> Result<(), TerminalControlsError> {
    let mut transaction = crate::database::begin_write(connection)
        .await
        .context("starting control arrangement update")?;
    require_revision(command.id, command.expected_revision, &mut transaction).await?;
    let title = command
        .changes
        .title
        .as_ref()
        .map(AsRef::as_ref)
        .into_option();
    sqlx::query!("UPDATE terminal_controls SET title = COALESCE(?2, title), revision = revision + 1 WHERE terminal_controls_id = ?1",command.id.as_ref(),title).execute(&mut *transaction).await.map_err(write_error)?;
    if let SetField::Set(variants) = command.changes.variants {
        write_variants(command.id, &variants, &mut transaction).await?;
    }
    transaction
        .commit()
        .await
        .context("committing control arrangement update")?;
    Ok(())
}
