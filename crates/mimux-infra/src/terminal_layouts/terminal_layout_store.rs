use anyhow::Context as _;
use mimux_application::terminal_layouts::{
    TerminalLayoutError, terminal_layout_store::TerminalLayoutStore,
};
use mimux_models::terminal_layout::TerminalLayoutId;

use crate::app_db::SqliteAppDbTransaction;

pub struct SqliteTerminalLayoutStore;
impl TerminalLayoutStore<SqliteAppDbTransaction> for SqliteTerminalLayoutStore {
    async fn is_default(
        &self,
        id: TerminalLayoutId,
        tx: &mut SqliteAppDbTransaction,
    ) -> anyhow::Result<bool> {
        sqlx::query_scalar!("SELECT EXISTS(SELECT 1 FROM system_settings WHERE default_terminal_layout_id = ?1) AS `in_use!: bool`", id.as_ref()).fetch_one(tx.connection()).await.context("checking terminal layout usage")
    }
    async fn delete(
        &self,
        id: TerminalLayoutId,
        tx: &mut SqliteAppDbTransaction,
    ) -> Result<bool, TerminalLayoutError> {
        crate::projects::project_cache::before_project_write(tx).await;
        let result = sqlx::query!(
            "DELETE FROM terminal_layout WHERE terminal_layout_id = ?1",
            id.as_ref()
        )
        .execute(tx.connection())
        .await
        .map_err(|error| {
            if error
                .as_database_error()
                .is_some_and(|error| error.kind() == sqlx::error::ErrorKind::ForeignKeyViolation)
            {
                TerminalLayoutError::InUse
            } else {
                TerminalLayoutError::Unexpected(
                    anyhow::Error::new(error).context("deleting terminal layout"),
                )
            }
        })?;
        Ok(result.rows_affected() != 0)
    }
}
