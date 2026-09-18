use mimux_models::TerminalActionId;
use sqlx::error::ErrorKind;
use thiserror::Error;

#[derive(Debug)]
pub struct DeleteTerminalAction {
    pub terminal_action_id: TerminalActionId,
}

#[derive(Debug, Error)]
pub enum DeleteTerminalActionError {
    #[error("terminal action not found: {0}")]
    NotFound(TerminalActionId),
    #[error("terminal action is used by a terminal setup: {0}")]
    InUse(TerminalActionId),
    #[error(transparent)]
    Unexpected(#[from] anyhow::Error),
}

#[cqrsy::command]
pub async fn execute(
    command: DeleteTerminalAction,
    connection: &mut sqlx::SqliteConnection,
) -> Result<(), DeleteTerminalActionError> {
    let delete = sqlx::query_scalar!(
        r#"
        DELETE FROM terminal_action
        WHERE terminal_action_id = ?1
        RETURNING terminal_action_id AS "terminal_action_id!: i64"
        "#,
        command.terminal_action_id.as_ref(),
    )
    .fetch_optional(connection)
    .await;
    match delete {
        Ok(Some(_)) => {}
        Ok(None) => {
            return Err(DeleteTerminalActionError::NotFound(
                command.terminal_action_id,
            ));
        }
        Err(error)
            if error
                .as_database_error()
                .is_some_and(is_foreign_key_restriction) =>
        {
            return Err(DeleteTerminalActionError::InUse(command.terminal_action_id));
        }
        Err(error) => {
            return Err(anyhow::Error::new(error)
                .context("deleting terminal action")
                .into());
        }
    }
    Ok(())
}

fn is_foreign_key_restriction(error: &dyn sqlx::error::DatabaseError) -> bool {
    // SQLite reports ON DELETE RESTRICT as SQLITE_CONSTRAINT_TRIGGER.
    error.kind() == ErrorKind::ForeignKeyViolation || error.code().as_deref() == Some("1811")
}
