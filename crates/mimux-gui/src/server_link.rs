//! What a window last learned about reaching its Mimux server, shared between the task that
//! follows the server and the window that shows it, which can ask for another attempt at once.

use std::{sync::Arc, time::Instant};

use tokio::sync::watch;

/// Whether the window's connection to its server holds.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub enum ServerReach {
    /// The window reached the server, or has not lost it since it launched.
    #[default]
    Reached,
    /// The connection failed; the next attempt starts at `retry_at`.
    Lost {
        /// The transport or gRPC error.
        cause: String,
        retry_at: Instant,
    },
}

/// One server's reach and retry requests; clones share them.
#[derive(Clone, Debug)]
pub struct ServerLink {
    reach: Arc<watch::Sender<ServerReach>>,
    retry: Arc<watch::Sender<()>>,
}

impl Default for ServerLink {
    fn default() -> Self {
        Self {
            reach: Arc::new(watch::Sender::new(ServerReach::Reached)),
            retry: Arc::new(watch::Sender::new(())),
        }
    }
}

impl ServerLink {
    pub fn reached(&self) {
        self.reach.send_if_modified(|reach| {
            let lost = *reach != ServerReach::Reached;
            *reach = ServerReach::Reached;
            lost
        });
    }

    pub fn lost(&self, cause: String, retry_at: Instant) {
        self.reach
            .send_replace(ServerReach::Lost { cause, retry_at });
    }

    #[must_use]
    pub fn reach(&self) -> watch::Receiver<ServerReach> {
        self.reach.subscribe()
    }

    /// Asks the follower of the server to try again without waiting out its backoff.
    pub fn retry_now(&self) {
        self.retry.send_replace(());
    }

    /// Receives the retry requests made after this call.
    #[must_use]
    pub fn retry_requests(&self) -> watch::Receiver<()> {
        self.retry.subscribe()
    }
}
