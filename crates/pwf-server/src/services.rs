use std::sync::Arc;

use crate::AppState;

mod confirmation;
mod note;
mod project;
mod session;
mod settings;
mod task;
mod task_group;

pub(crate) use confirmation::ConfirmationStreams;
pub(crate) use note::NoteGrpcService;
pub(crate) use project::ProjectGrpcService;
pub(crate) use session::SessionGrpcService;
pub(crate) use settings::SettingsGrpcService;
pub(crate) use task::TaskGrpcService;
pub(crate) use task_group::TaskGroupGrpcService;

/// Drives `operation`, built from the module's state, to its end on a blocking thread.
///
/// Handlers run their interactors through it when those reach task files, notes, or settings
/// through the synchronous ports, so that file access does not stall the runtime mimux-server
/// shares with its other services. The operation runs on even when the caller goes away.
pub(crate) async fn run_blocking_read<T, Operation, Run>(
    state: &AppState,
    operation: Operation,
) -> Result<T, tonic::Status>
where
    Operation: FnOnce(AppState) -> Run,
    Run: Future<Output = T> + Send + 'static,
    T: Send + 'static,
{
    let run = operation(state.clone());
    let runtime = tokio::runtime::Handle::current();
    run_blocking(move || runtime.block_on(run)).await
}

/// Runs `operation` as [`run_blocking_read`] does, holding the task-writer guard, which it takes on
/// the runtime first so that waiting for other writers holds no blocking thread.
pub(crate) async fn run_blocking_mutation<T, Operation, Run>(
    state: &AppState,
    operation: Operation,
) -> Result<T, tonic::Status>
where
    Operation: FnOnce(AppState) -> Run,
    Run: Future<Output = T> + Send + 'static,
    T: Send + 'static,
{
    let mutation_guard = Arc::clone(&state.mutations).lock_owned().await;
    run_blocking_read(state, move |state| {
        let run = operation(state);
        async move {
            let _mutation_guard = mutation_guard;
            run.await
        }
    })
    .await
}

pub(crate) async fn run_blocking<T>(
    operation: impl FnOnce() -> T + Send + 'static,
) -> Result<T, tonic::Status>
where
    T: Send + 'static,
{
    tokio::task::spawn_blocking(operation)
        .await
        .map_err(|error| {
            tracing::error!(error = ?error, "gRPC blocking task failed");
            tonic::Status::internal("server operation failed")
        })
}
