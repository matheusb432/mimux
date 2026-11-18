use std::{future::Future, sync::Arc, time::Duration};

use anyhow::Context as _;
use futures::future::BoxFuture;
use pwf_application::ports::confirmation::{ConfirmationClient, ConfirmationClientError};
use tokio::sync::{Mutex, OwnedMutexGuard, mpsc, watch};
use tokio_util::task::TaskTracker;
use tonic::{Code, Status, Streaming};

use crate::AppState;

const CONFIRMATION_TIMEOUT: Duration = Duration::from_mins(30);
const TASK_WRITERS_WAIT_MAX: Duration = Duration::from_secs(30);

/// The confirmation streams this server is running, which it ends when it shuts down.
#[derive(Clone)]
pub(crate) struct ConfirmationStreams {
    closing: Arc<watch::Sender<bool>>,
    tasks: TaskTracker,
}

impl Default for ConfirmationStreams {
    fn default() -> Self {
        Self {
            closing: Arc::new(watch::channel(false).0),
            tasks: TaskTracker::new(),
        }
    }
}

impl ConfirmationStreams {
    pub(super) fn spawn(&self, stream: impl Future<Output = ()> + Send + 'static) {
        self.tasks.spawn(stream);
    }

    /// Answers every prompt still waiting for its decision; accepted work runs to its end.
    pub(crate) fn close(&self) {
        self.closing.send_replace(true);
        self.tasks.close();
    }

    /// Resolves once [`Self::close`] was called and every stream's task has ended.
    pub(crate) async fn finished(&self) {
        self.tasks.wait().await;
    }
}

pub(super) struct GrpcConfirmationClient<Payload, ClientMessage, ServerMessage> {
    inbound: Streaming<ClientMessage>,
    outbound: mpsc::Sender<Result<ServerMessage, Status>>,
    preflight: fn(Payload) -> ServerMessage,
    decision: fn(ClientMessage) -> Result<bool, ConfirmationClientError>,
    closing: watch::Receiver<bool>,
    task_writers: Arc<Mutex<()>>,
    task_writers_guard: Option<OwnedMutexGuard<()>>,
}

impl<Payload, ClientMessage, ServerMessage>
    GrpcConfirmationClient<Payload, ClientMessage, ServerMessage>
{
    pub(super) fn new(
        state: &AppState,
        inbound: Streaming<ClientMessage>,
        outbound: mpsc::Sender<Result<ServerMessage, Status>>,
        preflight: fn(Payload) -> ServerMessage,
        decision: fn(ClientMessage) -> Result<bool, ConfirmationClientError>,
    ) -> Self {
        Self {
            inbound,
            outbound,
            preflight,
            decision,
            closing: state.confirmation_streams.closing.subscribe(),
            task_writers: Arc::clone(&state.mutations),
            task_writers_guard: None,
        }
    }
}

impl<Payload, ClientMessage, ServerMessage> ConfirmationClient
    for GrpcConfirmationClient<Payload, ClientMessage, ServerMessage>
where
    Payload: Send + 'static,
    ClientMessage: Send + Sync + 'static,
    ServerMessage: Send + 'static,
{
    type Confirmation = Payload;

    fn confirm(
        &mut self,
        confirmation: Payload,
    ) -> BoxFuture<'_, Result<bool, ConfirmationClientError>> {
        Box::pin(async move {
            self.task_writers_guard.take();
            let preflight = (self.preflight)(confirmation);
            self.outbound
                .send(Ok(preflight))
                .await
                .map_err(|_| ConfirmationClientError::InteractionClosed)?;
            let message = tokio::select! {
                message = tokio::time::timeout(CONFIRMATION_TIMEOUT, self.inbound.message()) => {
                    message
                        .map_err(|_| ConfirmationClientError::DecisionTimedOut)?
                        .context("failed to receive confirmation decision")?
                        .ok_or(ConfirmationClientError::InteractionClosed)?
                }
                _ = self.closing.wait_for(|closing| *closing) => {
                    return Err(ConfirmationClientError::ServerStopping);
                }
            };
            (self.decision)(message)
        })
    }

    fn lock_task_writers(&mut self) -> BoxFuture<'_, Result<(), ConfirmationClientError>> {
        Box::pin(async move {
            let guard =
                acquire_task_writers(Arc::clone(&self.task_writers), TASK_WRITERS_WAIT_MAX).await?;
            self.task_writers_guard = Some(guard);
            Ok(())
        })
    }
}

async fn acquire_task_writers(
    task_writers: Arc<Mutex<()>>,
    wait_max: Duration,
) -> Result<OwnedMutexGuard<()>, ConfirmationClientError> {
    tokio::time::timeout(wait_max, task_writers.lock_owned())
        .await
        .map_err(|_| ConfirmationClientError::WritersBusy { waited: wait_max })
}

pub(super) fn confirmation_status(error: &ConfirmationClientError) -> Status {
    let code = match error {
        ConfirmationClientError::InteractionClosed => Code::Cancelled,
        ConfirmationClientError::DecisionTimedOut => Code::DeadlineExceeded,
        ConfirmationClientError::UnexpectedMessage => Code::InvalidArgument,
        ConfirmationClientError::ServerStopping
        | ConfirmationClientError::WritersBusy { .. }
        | ConfirmationClientError::ReceiveDecision(_) => Code::Unavailable,
    };
    Status::new(code, error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(start_paused = true)]
    async fn waiting_for_the_task_writers_is_bounded() {
        let task_writers = Arc::new(Mutex::new(()));
        let held = Arc::clone(&task_writers).lock_owned().await;

        let error = acquire_task_writers(Arc::clone(&task_writers), TASK_WRITERS_WAIT_MAX)
            .await
            .unwrap_err();
        assert!(matches!(
            error,
            ConfirmationClientError::WritersBusy {
                waited: TASK_WRITERS_WAIT_MAX
            }
        ));
        assert_eq!(confirmation_status(&error).code(), Code::Unavailable);

        drop(held);
        assert!(
            acquire_task_writers(task_writers, TASK_WRITERS_WAIT_MAX)
                .await
                .is_ok()
        );
    }
}
