//! Plans, confirms, and dispatches one session as a single application operation.
use pwf_models::{
    project::HomeDirectory,
    session::{SessionId, SessionLaunchContext},
};
use pwf_wire::task::session::{
    DispatchedSession, PlanSession, PreparedSessionDispatch, SessionDispatchPreflight, SessionPlan,
};

use super::prepare_session::{self, PrepareSessionError, SessionPlanningClients};
use crate::ports::{
    confirmation::{ConfirmationClient, ConfirmationClientError},
    project_directory::ProjectDirectoryClient,
    project_store::ProjectStore,
    project_worktree::ProjectWorktreeClient,
    task_vault::{ExpectedTaskRevision, TaskMutationError, TaskVault},
    user_settings::UserSettingsReader,
};

#[derive(Debug, thiserror::Error)]
pub enum DispatchConfirmedSessionError {
    #[error(transparent)]
    Prepare(#[from] PrepareSessionError),
    #[error(transparent)]
    Confirmation(#[from] ConfirmationClientError),
    #[error(transparent)]
    Mutation(#[from] TaskMutationError<anyhow::Error>),
}

#[cqrsy::command]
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
    session_id: &SessionId,
    confirmation: &mut dyn ConfirmationClient<Confirmation = SessionDispatchPreflight>,
) -> Result<DispatchedSession, DispatchConfirmedSessionError> {
    let PreparedSessionDispatch {
        project,
        plan,
        confirmation: details,
        warnings,
        task_revisions,
    } = prepare_session::execute(command, store, project_store, home, clients).await?;
    let preflight = SessionDispatchPreflight {
        resolved_agent: plan.launch.resolved_agent.clone(),
        task_ids: plan.launch.task_ids.clone(),
        worktree: plan.worktree.clone(),
        confirmation: details,
        warnings,
    };
    if !confirmation.confirm(preflight).await? {
        return Ok(DispatchedSession::Aborted);
    }
    confirmation.lock_task_writers().await?;
    let expected = task_revisions
        .into_iter()
        .map(|task| ExpectedTaskRevision {
            id: task.task_id,
            revision: task.revision,
        })
        .collect();
    crate::task::commit_task_writes(store, &project, expected, Vec::new())?;
    Ok(inline_launch(plan, session_id))
}

/// Describes what the frontend starts on its own host; nothing here touches the agent.
fn inline_launch(plan: SessionPlan, session_id: &SessionId) -> DispatchedSession {
    let SessionPlan { launch, worktree } = plan;
    DispatchedSession::InlineLaunch {
        launch_context: SessionLaunchContext {
            session_id: session_id.clone(),
            agent: launch.resolved_agent.agent,
            task_ids: launch.task_ids.clone(),
        },
        launch: Box::new(launch),
        setup: worktree.and_then(|worktree| worktree.setup),
    }
}
