use anyhow::Context as _;
use mimux_application::profile_terminal_tabs::project_terminal_tab_store::ProjectTerminalTabStore;
use mimux_models::{ProjectId, ProjectMuxSessionName};

use crate::app_db::SqliteAppDbTransaction;

pub struct SqliteTerminalTabStore;
impl ProjectTerminalTabStore<SqliteAppDbTransaction> for SqliteTerminalTabStore {
    async fn close_for_project(
        &self,
        id: &ProjectId,
        tx: &mut SqliteAppDbTransaction,
    ) -> anyhow::Result<()> {
        sqlx::query!(
            "DELETE FROM profile_terminal_tab WHERE project_id = ?1",
            id.as_ref()
        )
        .execute(tx.connection())
        .await
        .context("closing project terminal tabs")?;
        Ok(())
    }
    async fn close_for_project_rename(
        &self,
        id: &ProjectId,
        name: &ProjectMuxSessionName,
        tx: &mut SqliteAppDbTransaction,
    ) -> anyhow::Result<()> {
        sqlx::query!("DELETE FROM profile_terminal_tab WHERE project_id = ?1 AND EXISTS (SELECT 1 FROM project WHERE project_id = ?1 AND mux_session_name <> ?2)", id.as_ref(), name.as_ref()).execute(tx.connection()).await.context("closing terminal tabs after project session rename")?;
        Ok(())
    }
}
