use mimux_models::CmdPaletteActionId;
use sqlx::error::ErrorKind;
use thiserror::Error;

use crate::ports::AppDbStore;

#[derive(Debug)]
pub struct DeleteCmdPaletteAction {
    pub cmd_palette_action_id: CmdPaletteActionId,
}

#[derive(Debug, Error)]
pub enum DeleteCmdPaletteActionError {
    #[error("command palette action not found: {0}")]
    NotFound(CmdPaletteActionId),
    #[error("command palette action is used by a profile menu: {0}")]
    InUse(CmdPaletteActionId),
    #[error(transparent)]
    Unexpected(#[from] anyhow::Error),
}

#[cqrsy::command]
pub async fn execute(
    command: DeleteCmdPaletteAction,
    database: &impl AppDbStore,
) -> Result<(), DeleteCmdPaletteActionError> {
    let delete = sqlx::query_scalar!(
        r#"
        DELETE FROM cmd_palette_action
        WHERE cmd_palette_action_id = ?1
        RETURNING cmd_palette_action_id AS "cmd_palette_action_id!: i64"
        "#,
        command.cmd_palette_action_id.as_ref(),
    )
    .fetch_optional(database.pool())
    .await;
    match delete {
        Ok(Some(_)) => {}
        Ok(None) => {
            return Err(DeleteCmdPaletteActionError::NotFound(
                command.cmd_palette_action_id,
            ));
        }
        Err(error)
            if error
                .as_database_error()
                .is_some_and(is_foreign_key_restriction) =>
        {
            return Err(DeleteCmdPaletteActionError::InUse(
                command.cmd_palette_action_id,
            ));
        }
        Err(error) => {
            return Err(anyhow::Error::new(error)
                .context("deleting command palette action")
                .into());
        }
    }
    Ok(())
}

fn is_foreign_key_restriction(error: &dyn sqlx::error::DatabaseError) -> bool {
    // SQLite reports ON DELETE RESTRICT as SQLITE_CONSTRAINT_TRIGGER.
    error.kind() == ErrorKind::ForeignKeyViolation || error.code().as_deref() == Some("1811")
}
