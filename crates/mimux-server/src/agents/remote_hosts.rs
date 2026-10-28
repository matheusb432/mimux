//! Observes a configured host's agents through its own Mimux.

use std::time::Duration;

use mimux_models::{
    RemoteHost,
    agents::{AgentStatuses, AgentsSnapshot, RemoteHostAgentsObservation},
};
use mimux_wire::pb;
use prost::Message as _;

use super::AgentMonitor;

const RETRY_DELAY_MIN: Duration = Duration::from_secs(2);
const RETRY_DELAY_MAX: Duration = Duration::from_mins(1);

/// Follows `host`'s agents until cancelled, reporting why it cannot while the host or its Mimux
/// is unavailable and retrying with backoff.
pub(super) async fn observe(monitor: &AgentMonitor, host: RemoteHost) {
    let mut delay = RETRY_DELAY_MIN;
    loop {
        let reason = match monitor.0.ssh.watch_agents(&host) {
            Err(error) => format!("{error:#}"),
            Ok(mut observer) => loop {
                match observer.next_frame().await.and_then(|frame| decode(&frame)) {
                    Ok(agents) => {
                        delay = RETRY_DELAY_MIN;
                        monitor.record_remote(&host, RemoteHostAgentsObservation::Observed(agents));
                    }
                    Err(error) => break format!("{error:#}"),
                }
            },
        };
        tracing::debug!(%host, %reason, "observing remote agents failed");
        monitor.record_remote(&host, RemoteHostAgentsObservation::Unreachable(reason));
        tokio::time::sleep(delay).await;
        delay = delay.saturating_mul(2).min(RETRY_DELAY_MAX);
    }
}

/// A host's own agents from one of its snapshots.
fn decode(frame: &[u8]) -> anyhow::Result<AgentStatuses> {
    let response = pb::WatchAgentsResponse::decode(frame)?;
    Ok(AgentsSnapshot::try_from(response)?.local)
}
