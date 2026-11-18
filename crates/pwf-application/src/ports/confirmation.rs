use std::time::Duration;

use futures::future::BoxFuture;

#[derive(Debug, thiserror::Error)]
pub enum ConfirmationClientError {
    #[error("confirmation interaction closed")]
    InteractionClosed,
    #[error("confirmation decision timed out")]
    DecisionTimedOut,
    #[error("confirmation client returned an unexpected message")]
    UnexpectedMessage,
    #[error("pwf-server is shutting down; nothing was changed")]
    ServerStopping,
    #[error("task writers stayed busy for {} seconds; nothing was changed", .waited.as_secs())]
    WritersBusy { waited: Duration },
    #[error(transparent)]
    ReceiveDecision(#[from] anyhow::Error),
}

pub trait ConfirmationClient: Send + Sync + 'static {
    type Confirmation: Send;

    /// Sends `confirmation` and waits for the frontend's decision without holding the task-writer
    /// guard, so another write can complete while the prompt is open and make what the frontend saw
    /// stale.
    fn confirm(
        &mut self,
        confirmation: Self::Confirmation,
    ) -> BoxFuture<'_, Result<bool, ConfirmationClientError>>;

    /// Keeps other task writers out for the rest of this interaction. An accepted decision calls
    /// this before revalidating what the frontend saw.
    fn lock_task_writers(&mut self) -> BoxFuture<'_, Result<(), ConfirmationClientError>> {
        Box::pin(std::future::ready(Ok(())))
    }
}
