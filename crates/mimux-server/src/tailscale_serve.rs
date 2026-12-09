//! Whether Tailscale Serve maps this server, read for what follows the mapping: the origin
//! replication announces to its peers and the addresses the stream listener binds.

use std::{sync::Arc, time::Duration};

use mimux_models::connections::TailscaleServeReport;
use tokio_util::sync::CancellationToken;

use crate::{webtransport::TransportRuntime, workspace_replication::WorkspaceReplication};

#[cfg(test)]
mod tests;

/// How often the mapping is read while a reader follows it on its own, beside the reads that
/// Tailscale requests and clients cause.
const TAILSCALE_SERVE_READ_INTERVAL: Duration = Duration::from_mins(10);
/// The least time from one read to the next that the stream listener or replication asks for.
const TAILSCALE_SERVE_READ_SPACING_MIN: Duration = Duration::from_secs(30);

/// What follows the Tailscale Serve mapping, which each read of it updates together.
#[derive(Clone)]
pub(crate) struct TailscaleServe {
    workspace: WorkspaceReplication,
    transport: Arc<TransportRuntime>,
}

impl TailscaleServe {
    pub(crate) const fn new(
        workspace: WorkspaceReplication,
        transport: Arc<TransportRuntime>,
    ) -> Self {
        Self {
            workspace,
            transport,
        }
    }

    /// Records what `report` says of the mapping: the origin this box announces to its peers,
    /// and the addresses its stream listener binds.
    pub(crate) async fn note(&self, report: &TailscaleServeReport) {
        self.workspace.note_tailscale_access(&report.access);
        self.transport.note_tailscale_serve(report).await;
    }

    /// Reads the mapping with `read` and notes each report, until `shutdown`: at once and then
    /// every few minutes while `reads_unasked` or this box has joined peers, and soon after the
    /// stream listener or replication asks, at least [`TAILSCALE_SERVE_READ_SPACING_MIN`] after the
    /// read before.
    pub(crate) async fn follow<Read>(
        self,
        read: impl Fn() -> Read,
        reads_unasked: bool,
        shutdown: CancellationToken,
    ) where
        Read: Future<Output = TailscaleServeReport>,
    {
        let mut read_at = None::<tokio::time::Instant>;
        let mut asked = false;
        loop {
            if asked || reads_unasked || self.workspace.has_joined_peers() {
                let report = tokio::select! {
                    () = shutdown.cancelled() => return,
                    report = read() => report,
                };
                self.note(&report).await;
                read_at = Some(tokio::time::Instant::now());
            }
            asked = tokio::select! {
                () = shutdown.cancelled() => return,
                () = tokio::time::sleep(TAILSCALE_SERVE_READ_INTERVAL) => false,
                () = self.transport.tailscale_serve_read_requested() => true,
                () = self.workspace.announced_origin_read_requested() => true,
            };
            if asked && let Some(read_at) = read_at {
                tokio::select! {
                    () = shutdown.cancelled() => return,
                    () = tokio::time::sleep_until(read_at + TAILSCALE_SERVE_READ_SPACING_MIN) => {}
                }
            }
        }
    }
}
