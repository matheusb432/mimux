//! The rows the tasks and git modules keep for each core project, which a project's deletion
//! drops in core's write.

use anyhow::Context as _;
use gtl_server::delete_project_settings;
use mimux_application::ports::ProjectModuleRows;
use mimux_infra::app_db::SqliteAppDbTransaction;
use mimux_models::ProjectId;

/// The project rows of the modules this server hosts, each dropped through its module.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct HostedModuleProjectRows;

impl ProjectModuleRows<SqliteAppDbTransaction> for HostedModuleProjectRows {
    /// A core ID that a module's IDs cannot spell has no rows in that module.
    async fn delete(
        &self,
        id: &ProjectId,
        tx: &mut SqliteAppDbTransaction,
    ) -> anyhow::Result<bool> {
        let tasks_held = match pwf_models::project::ProjectId::try_new(id.as_ref()) {
            Ok(tasks_id) => pwf_server::delete_project_settings(&tasks_id, tx.module_connection())
                .await
                .context("deleting the tasks module's project settings")?,
            Err(_) => false,
        };
        let git_held = match gtl_models::projects::catalogue::ProjectId::try_new(id.to_string()) {
            Ok(git_id) => delete_project_settings::execute(&git_id, tx.module_connection())
                .await
                .context("deleting the git module's project settings")?,
            Err(_) => false,
        };
        Ok(tasks_held || git_held)
    }
}
