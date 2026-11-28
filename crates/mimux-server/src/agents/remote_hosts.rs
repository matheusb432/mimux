//! Observes a configured host through its own Mimux: always for its threads' rows while this
//! host stores threads, and for its live agents while some watcher here follows every agent. A
//! change of either, or a sync request, reconnects.

use std::time::{Duration, Instant};

use mimux_infra::ssh::{AgentWatchSync, SshAgentsObserver};
use mimux_models::{
    RemoteHost,
    agents::{
        AgentHostSync, AgentStoreIncarnation, AgentSyncAnnouncement, AgentSyncRows, AgentsSnapshot,
        RemoteHostAgentsObservation,
    },
};
use mimux_wire::pb;
use prost::Message as _;

use super::{
    AgentMonitor,
    thread_sync::{AgentSyncRefusal, accept_announcement},
};
use crate::{demand, retry_delay::RetryDelay};

const RETRY_DELAY_MIN: Duration = Duration::from_secs(2);
const RETRY_DELAY_MAX: Duration = Duration::from_mins(2);
const RETRY_REQUEST_SPACING_MIN: Duration = Duration::from_secs(3);
/// Keeps observing other hosts' live agents this long after their last watcher leaves, so a
/// client that reconnects or reloads finds them current rather than reconnecting each host.
const WATCHERS_GONE_LINGER: Duration = Duration::from_secs(30);

/// What an observation follows of a host.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct ObservationMode {
    /// Someone here follows every agent, so the host's live agents are wanted.
    live: bool,
    /// The host's rows are replicated.
    sync: bool,
}

enum ObservationEnd {
    /// The host or its Mimux failed, or was refused, for this reason.
    Failed(anyhow::Error),
    /// The host's Mimux predates replication, and nobody here wants its live agents.
    Unsupported,
}

/// Follows `host` until cancelled. Once the last watcher of every agent has gone, its live
/// agents return to pending, so a later watcher does not see them as they were, and its rows
/// keep arriving. After a failure it retries on its backoff, and sooner on a listing request or
/// once the host monitor finds the host answering again; listing requests do not hasten it while
/// the monitor holds the host as not answering. Every connection asks for its rows again, so a host
/// whose Mimux predated replication is pulled once it is upgraded; until then it is retried with
/// the backoff.
pub(super) async fn observe(monitor: &AgentMonitor, host: RemoteHost) {
    let mut watchers = monitor.0.remote_demand.subscribe();
    let mut syncs = monitor.0.sync_requests.subscribe();
    let mut requests = monitor.0.remote_hosts.listing_requests();
    let timers = monitor.0.remote_hosts.timer_divisor();
    let mut delays = RetryDelay::new(
        timers.divide(RETRY_DELAY_MIN),
        timers.divide(RETRY_DELAY_MAX),
    );
    let replicates = monitor.replicates(&host);
    loop {
        let mode = ObservationMode {
            live: monitor.0.remote_demand.is_wanted(),
            sync: replicates,
        };
        if !mode.live && !mode.sync {
            demand::arrived(&mut watchers).await;
            continue;
        }
        syncs.borrow_and_update();
        requests.borrow_and_update();
        let started = Instant::now();
        let ended = tokio::select! {
            ended = follow_host(monitor, &host, mode, &mut delays) => ended,
            () = mode_changed(&mut watchers, mode) => {
                left_live(monitor, &host, mode);
                continue;
            }
            Ok(()) = syncs.changed() => {
                delays.after(true);
                continue;
            }
        };
        if let ObservationEnd::Failed(error) = ended {
            let reason = format!("{error:#}");
            tracing::debug!(%host, %reason, "observing remote agents failed");
            if mode.live {
                monitor.record_remote(
                    &host,
                    RemoteHostAgentsObservation::Unreachable(reason.clone()),
                );
            }
            if mode.sync && monitor.record_peer_sync(&host, AgentHostSync::Unreachable(reason)) {
                report_other_name(&error);
            }
        }
        let delay = delays.after(false);
        // A host the monitor holds as not answering is left to its watcher, whose answer resumes
        // this observation, rather than tried again on each listing request.
        let unavailable = monitor.0.remote_hosts.holds_unavailable(&host);
        tokio::select! {
            () = tokio::time::sleep(delay.saturating_sub(started.elapsed())) => {}
            () = monitor.0.remote_hosts.answers_again(&host) => delays.reset(),
            Ok(()) = requests.changed(), if !unavailable => {
                tokio::time::sleep(
                    timers
                        .divide(RETRY_REQUEST_SPACING_MIN)
                        .saturating_sub(started.elapsed()),
                ).await;
            }
            Ok(()) = syncs.changed() => {}
            () = mode_changed(&mut watchers, mode) => left_live(monitor, &host, mode),
        }
    }
}

/// Warns once a host's refusal for announcing another machine's name begins: saved tabs and agent
/// threads name machines by the name each announces, so a host whose alias here differs reads as
/// another machine.
fn report_other_name(error: &anyhow::Error) {
    if let Some(AgentSyncRefusal::OtherName { dialed, announced }) = error.downcast_ref() {
        tracing::warn!(
            host = %dialed,
            announced = %announced,
            "a configured host announces another machine name; its `[remote] name` must equal \
             the alias this machine dials it by"
        );
    }
}

/// Resolves once the observation `mode` is no longer the one wanted: live agents a while after
/// their last watcher left, or rows alone once a watcher arrives.
async fn mode_changed(watchers: &mut tokio::sync::watch::Receiver<usize>, mode: ObservationMode) {
    if mode.live {
        demand::gone_for(watchers, WATCHERS_GONE_LINGER).await;
    } else {
        demand::arrived(watchers).await;
    }
}

fn left_live(monitor: &AgentMonitor, host: &RemoteHost, mode: ObservationMode) {
    if mode.live {
        tracing::debug!(%host, "no watcher wants remote agents");
        monitor.record_remote(host, RemoteHostAgentsObservation::Pending);
    }
}

/// Connects to `host` for what `mode` follows, then follows it until it fails.
async fn follow_host(
    monitor: &AgentMonitor,
    host: &RemoteHost,
    mode: ObservationMode,
    delays: &mut RetryDelay,
) -> ObservationEnd {
    let sync = if mode.sync {
        match monitor.sync_cursor(host).await {
            Ok(cursor) => Some(AgentWatchSync {
                cursor,
                rows_only: !mode.live,
            }),
            Err(error) => return ObservationEnd::Failed(error),
        }
    } else {
        None
    };
    match monitor.0.remote_hosts.client.watch_agents(host, sync) {
        Err(error) => ObservationEnd::Failed(error),
        Ok(observer) => follow_observer(monitor, host, observer, mode, delays).await,
    }
}

async fn next_response(
    observer: &mut SshAgentsObserver,
) -> anyhow::Result<pb::WatchAgentsResponse> {
    let frame = observer.next_frame().await?;
    Ok(pb::WatchAgentsResponse::decode(frame.as_slice())?)
}

/// Follows the host's responses: for a sync, its announcement, then its rows, merged as they
/// arrive, and its live agents when `mode` wants them; a host that sends no announcement
/// predates replication, and only its live agents can be followed.
async fn follow_observer(
    monitor: &AgentMonitor,
    host: &RemoteHost,
    mut observer: SshAgentsObserver,
    mode: ObservationMode,
    delays: &mut RetryDelay,
) -> ObservationEnd {
    let mut following = HostFollowing {
        monitor,
        host,
        live: mode.live,
        incarnation: None,
        followed: None,
    };
    let mut response = match next_response(&mut observer).await {
        Ok(response) => response,
        Err(error) => return ObservationEnd::Failed(error),
    };
    if mode.sync {
        let Some(announcement) = response.sync_announcement.take() else {
            tracing::debug!(%host, "the host's Mimux predates agent thread replication");
            monitor.record_peer_sync(host, AgentHostSync::Unsupported);
            if !mode.live {
                return ObservationEnd::Unsupported;
            }
            return following.follow_live(observer, response, delays).await;
        };
        match accept(host, announcement) {
            Ok(incarnation) => following.incarnation = Some(incarnation),
            Err(error) => return ObservationEnd::Failed(error),
        }
        monitor.record_peer_sync(host, AgentHostSync::Synced);
        delays.after(true);
        response = match next_response(&mut observer).await {
            Ok(response) => response,
            Err(error) => return ObservationEnd::Failed(error),
        };
    }
    following.follow_live(observer, response, delays).await
}

fn accept(
    host: &RemoteHost,
    announcement: pb::AgentSyncAnnouncement,
) -> anyhow::Result<AgentStoreIncarnation> {
    let announcement = AgentSyncAnnouncement::try_from(announcement)?;
    Ok(accept_announcement(host, announcement)?)
}

/// What one connection to a host followed so far.
struct HostFollowing<'a> {
    monitor: &'a AgentMonitor,
    host: &'a RemoteHost,
    /// Whether the host's live agents are wanted; a host asked for rows alone sends none.
    live: bool,
    /// The store incarnation the host announced, whose rows follow.
    incarnation: Option<AgentStoreIncarnation>,
    followed: Option<AgentsSnapshot>,
}

impl HostFollowing<'_> {
    /// Follows `first` and every later response until one fails.
    async fn follow_live(
        &mut self,
        mut observer: SshAgentsObserver,
        first: pb::WatchAgentsResponse,
        delays: &mut RetryDelay,
    ) -> ObservationEnd {
        let mut response = first;
        loop {
            if let Err(error) = self.follow(response).await {
                return ObservationEnd::Failed(error);
            }
            delays.after(true);
            response = match next_response(&mut observer).await {
                Ok(response) => response,
                Err(error) => return ObservationEnd::Failed(error),
            };
        }
    }

    /// Merges a response's rows, or records the host's agents after it: a complete snapshot, or,
    /// from a host whose Mimux sends them, changes to the snapshot its earlier responses built.
    async fn follow(&mut self, response: pb::WatchAgentsResponse) -> anyhow::Result<()> {
        if let Some(rows) = response.sync_rows {
            let incarnation = self.incarnation.ok_or_else(|| {
                anyhow::anyhow!("{} sent rows without announcing its store", self.host)
            })?;
            let rows = AgentSyncRows::try_from(rows)?;
            return self
                .monitor
                .merge_sync_rows(self.host, incarnation, rows)
                .await;
        }
        if !self.live {
            return Ok(());
        }
        let snapshot = mimux_wire::agents::follow_agents(self.followed.as_ref(), response)?;
        self.monitor.record_remote(
            self.host,
            RemoteHostAgentsObservation::Observed(snapshot.local.clone()),
        );
        self.followed = Some(snapshot);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_unavailable_hosts_agents_are_retried_down_to_every_two_minutes() {
        let mut delays = RetryDelay::new(RETRY_DELAY_MIN, RETRY_DELAY_MAX);
        let waits: Vec<_> = (0..8).map(|_| delays.after(false).as_secs()).collect();
        assert_eq!(waits, [2, 4, 8, 16, 32, 64, 120, 120]);
    }
}
