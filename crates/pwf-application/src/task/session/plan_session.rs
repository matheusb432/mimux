//! Plans a session for a dry run: everything dispatch prepares, with nothing retained or started.

use pwf_models::project::HomeDirectory;
use pwf_wire::task::session::{DryRunSession, PlanSession};

use super::prepare_session::{self, PrepareSessionError, SessionPlanningClients};
use crate::ports::{
    project_directory::ProjectDirectoryClient, project_store::ProjectStore,
    project_worktree::ProjectWorktreeClient, task_vault::TaskVault,
    user_settings::UserSettingsReader,
};

#[cqrsy::query]
pub async fn execute(
    command: &PlanSession,
    store: &impl TaskVault,
    project_store: &impl ProjectStore,
    home: &HomeDirectory,
    clients: &SessionPlanningClients<
        impl ProjectDirectoryClient,
        impl UserSettingsReader,
        impl ProjectWorktreeClient,
    >,
) -> Result<DryRunSession, PrepareSessionError> {
    let prepared = prepare_session::execute(command, store, project_store, home, clients).await?;
    Ok(DryRunSession {
        plan: prepared.plan,
        warnings: prepared.warnings,
    })
}
