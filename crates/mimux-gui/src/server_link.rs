//! What a window last learned about reaching its Mimux server, shared between the task that
//! follows the server and the window that shows it, which can ask for another attempt at once,
//! and the configured hosts the server last reported, which tab terminals on them wait for.

use std::{sync::Arc, time::Instant};

use mimux_models::RemoteHostSessions;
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
    /// The server answered but refused the window, which tries again only when asked.
    Refused {
        /// Why, in a few words: the failure's innermost error.
        reason: String,
        /// The whole failure.
        cause: String,
    },
}

/// One server's reach, retry requests, and configured hosts; clones share them.
#[derive(Clone, Debug)]
pub struct ServerLink {
    reach: Arc<watch::Sender<ServerReach>>,
    retry: Arc<watch::Sender<()>>,
    remote_hosts: Arc<watch::Sender<Vec<RemoteHostSessions>>>,
}

impl Default for ServerLink {
    fn default() -> Self {
        Self {
            reach: Arc::new(watch::Sender::new(ServerReach::Reached)),
            retry: Arc::new(watch::Sender::new(())),
            remote_hosts: Arc::new(watch::Sender::new(Vec::new())),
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

    /// Reports that the server answered but refused the window for `reason`, the innermost error
    /// of `cause`.
    pub fn refused(&self, reason: String, cause: String) {
        self.reach
            .send_replace(ServerReach::Refused { reason, cause });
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

    /// Records the configured hosts the server reported; an empty list, as while the server is
    /// lost, holds no tab terminal back.
    pub fn set_remote_hosts(&self, hosts: Vec<RemoteHostSessions>) {
        self.remote_hosts.send_if_modified(|current| {
            let changed = *current != hosts;
            *current = hosts;
            changed
        });
    }

    #[must_use]
    pub fn remote_hosts(&self) -> watch::Receiver<Vec<RemoteHostSessions>> {
        self.remote_hosts.subscribe()
    }
}
