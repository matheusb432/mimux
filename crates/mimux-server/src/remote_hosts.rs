//! The configured hosts' sessions, listed over SSH by each host's own Mimux while something wants
//! them.
//!
//! One command lists every pane of a host's sessions: it tells which sessions the host runs and,
//! for the activity monitor, what each shows. A host is scanned periodically only while a client
//! follows the listings or the activity of one of its sessions, and once for each explicit
//! request otherwise.

use std::{
    collections::HashMap,
    num::NonZeroU32,
    path::Path,
    sync::Arc,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use mimux_application::ports::terminal_activity_client::TerminalPaneInspection;
use mimux_infra::ssh::SshRemoteHosts;
use mimux_models::{
    MachineName, RemoteHost, RemoteHostConnection, RemoteHostListing, RemoteHostSessions,
    RemoteHostTime, RemoteHostUnavailable, SessionName,
};
use tokio::sync::{Mutex, MutexGuard, Notify, watch};
use tokio_util::sync::CancellationToken;

use crate::{
    demand::{self, Demand, Interest},
    retry_delay::RetryDelay,
};

mod terminal_relay;

pub(crate) use terminal_relay::RelayedTerminals;

/// Keeps listings, and with them a shared SSH connection, fresh between requests.
const LISTING_INTERVAL: Duration = Duration::from_secs(15);
/// Caps the wait between listings of an unavailable host, whose attempts each cost a connection.
const LISTING_DELAY_MAX: Duration = Duration::from_mins(2);
/// Spaces requested listings so frequent session lists cannot flood a host with connections.
const REQUESTED_LISTING_SPACING_MIN: Duration = Duration::from_secs(3);
/// Spaces the rescans that observed title changes request, since a program may animate its title.
const TITLE_SCAN_SPACING_MIN: Duration = Duration::from_secs(1);

/// Divides the waits between attempts at configured hosts: their periodic listings, the backoff
/// of their retries, and the spacing of requested attempts. Servers keep them whole unless a test
/// shortens them.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct RemoteHostTimerDivisor(NonZeroU32);

impl RemoteHostTimerDivisor {
    pub(crate) const WHOLE: Self = Self(NonZeroU32::MIN);

    pub(crate) const fn new(divisor: NonZeroU32) -> Self {
        Self(divisor)
    }

    pub(crate) fn divide(self, wait: Duration) -> Duration {
        wait / self.0.get()
    }
}

/// The panes a host's latest successful scan listed, shared with every follower.
pub(crate) type HostPanes = Arc<[TerminalPaneInspection]>;

/// One host's latest panes and who wants them kept current.
struct HostScans {
    panes: watch::Sender<Option<HostPanes>>,
    demand: Demand,
    rescans: Arc<Notify>,
}

/// A follower of one host's scans; the host stays scanned until it drops.
pub(crate) struct HostScanFollower {
    /// The host's latest successful scan, or `None` before its first.
    pub(crate) panes: watch::Receiver<Option<HostPanes>>,
    /// Asks for a rescan soon, as when an observed pane set its title.
    pub(crate) rescans: Arc<Notify>,
    _interest: Interest,
}

/// Listings that stay current while held, as a client following them needs.
pub(crate) struct ListingsFollower {
    pub(crate) listings: watch::Receiver<Vec<RemoteHostSessions>>,
    _interests: Vec<Interest>,
}

#[derive(Clone)]
pub(crate) struct RemoteHosts {
    configured: Arc<[RemoteHost]>,
    upstream: Option<RemoteHost>,
    operations: Arc<HashMap<RemoteHost, Mutex<()>>>,
    listings: watch::Sender<Vec<RemoteHostSessions>>,
    requests: watch::Sender<()>,
    scans: Arc<HashMap<RemoteHost, HostScans>>,
    timer_divisor: RemoteHostTimerDivisor,
    pub(crate) client: SshRemoteHosts,
}

impl RemoteHosts {
    pub(crate) fn new(configured: Vec<RemoteHost>, client: SshRemoteHosts) -> Self {
        let operations = configured
            .iter()
            .cloned()
            .map(|host| (host, Mutex::new(())))
            .collect();
        let listings = configured
            .iter()
            .map(|host| RemoteHostSessions {
                host: host.clone(),
                listing: RemoteHostListing::Pending,
                connection: RemoteHostConnection::default(),
            })
            .collect();
        let scans = configured
            .iter()
            .cloned()
            .map(|host| {
                let scans = HostScans {
                    panes: watch::Sender::new(None),
                    demand: Demand::default(),
                    rescans: Arc::new(Notify::new()),
                };
                (host, scans)
            })
            .collect();
        Self {
            configured: configured.into(),
            upstream: None,
            operations: Arc::new(operations),
            listings: watch::Sender::new(listings),
            requests: watch::Sender::new(()),
            scans: Arc::new(scans),
            timer_divisor: RemoteHostTimerDivisor::WHOLE,
            client,
        }
    }

    pub(crate) fn configured(&self) -> &[RemoteHost] {
        &self.configured
    }

    /// The configured host whose branches this machine's checkouts track.
    pub(crate) const fn upstream(&self) -> Option<&RemoteHost> {
        self.upstream.as_ref()
    }

    /// Names one of the configured hosts as the upstream; others are ignored.
    #[must_use]
    pub(crate) fn with_upstream(mut self, upstream: Option<RemoteHost>) -> Self {
        self.upstream = upstream.filter(|upstream| self.configured.contains(upstream));
        self
    }

    #[must_use]
    pub(crate) const fn with_timer_divisor(
        mut self,
        timer_divisor: RemoteHostTimerDivisor,
    ) -> Self {
        self.timer_divisor = timer_divisor;
        self
    }

    /// Divides the waits of everything that attempts the configured hosts.
    pub(crate) const fn timer_divisor(&self) -> RemoteHostTimerDivisor {
        self.timer_divisor
    }

    /// Serializes session effects with listing and snapshot publication.
    /// Unknown hosts stay unlocked so the application can report its ordinary validation error.
    pub(crate) async fn lock_host_operation(
        &self,
        host: &RemoteHost,
    ) -> Option<MutexGuard<'_, ()>> {
        Some(self.operations.get(host)?.lock().await)
    }

    /// Each configured host's latest listing, in configuration order.
    pub(crate) fn snapshot(&self) -> Vec<RemoteHostSessions> {
        self.listings.borrow().clone()
    }

    /// Follows the listings without keeping them current.
    pub(crate) fn subscribe(&self) -> watch::Receiver<Vec<RemoteHostSessions>> {
        self.listings.subscribe()
    }

    /// Follows the listings and keeps every host scanned while the follower is held.
    pub(crate) fn follow_listings(&self) -> ListingsFollower {
        ListingsFollower {
            listings: self.listings.subscribe(),
            _interests: self
                .scans
                .values()
                .map(|scans| scans.demand.register())
                .collect(),
        }
    }

    /// Follows `host`'s panes and keeps it scanned while the follower is held; `None` for a host
    /// that is not configured.
    pub(crate) fn follow_scans(&self, host: &RemoteHost) -> Option<HostScanFollower> {
        let scans = self.scans.get(host)?;
        Some(HostScanFollower {
            panes: scans.panes.subscribe(),
            rescans: Arc::clone(&scans.rescans),
            _interest: scans.demand.register(),
        })
    }

    pub(crate) fn record_observation(&self, observation: RemoteHostSessions) {
        self.store_listing(&observation.host, observation.listing);
    }

    /// Records that `host` did not answer an attempt other than a scan, as a failed scan would,
    /// keeping the root cause of `error` as the host's reason without the contexts that name the
    /// attempt, and returns the refusal the updated listing gives; `None` for a host that is not
    /// configured.
    pub(crate) fn record_unreachable(
        &self,
        host: &RemoteHost,
        error: &anyhow::Error,
    ) -> Option<RemoteHostUnavailable> {
        let listing = self.unreachable(host, error.root_cause().to_string());
        self.store_listing(host, listing);
        self.listings
            .borrow()
            .iter()
            .find(|state| &state.host == host)
            .and_then(RemoteHostSessions::unavailable)
    }

    /// Lists every host again soon, whatever its wait.
    pub(crate) fn request_listing(&self) {
        self.requests.send_replace(());
    }

    pub(crate) fn listing_requests(&self) -> watch::Receiver<()> {
        self.requests.subscribe()
    }

    /// Counts sessions created on a host as running until its next listing.
    pub(crate) fn record_created(&self, host: &RemoteHost, sessions: &[SessionName]) {
        self.listings.send_if_modified(|listings| {
            let running = listings
                .iter_mut()
                .find(|state| &state.host == host)
                .and_then(|state| match &mut state.listing {
                    RemoteHostListing::Running(running)
                    | RemoteHostListing::Unreachable {
                        last_known_sessions: running,
                        ..
                    } => Some(running),
                    RemoteHostListing::Pending => None,
                });
            let Some(running) = running else {
                return false;
            };
            let previous_count = running.len();
            running.extend(
                sessions
                    .iter()
                    .filter(|session| !running.contains(session))
                    .cloned()
                    .collect::<Vec<_>>(),
            );
            running.len() != previous_count
        });
    }

    /// Counts a session deleted on a host as ended until its next listing.
    pub(crate) fn record_deleted(&self, host: &RemoteHost, session: &SessionName) {
        self.listings.send_if_modified(|listings| {
            let running = listings
                .iter_mut()
                .find(|state| &state.host == host)
                .and_then(|state| match &mut state.listing {
                    RemoteHostListing::Running(running)
                    | RemoteHostListing::Unreachable {
                        last_known_sessions: running,
                        ..
                    } => Some(running),
                    RemoteHostListing::Pending => None,
                });
            let Some(running) = running else {
                return false;
            };
            let previous_count = running.len();
            running.retain(|running| running != session);
            running.len() != previous_count
        });
    }

    /// Lists each host until cancelled.
    pub(crate) async fn run(self, cancellation: CancellationToken) {
        let watchers = self
            .configured
            .iter()
            .map(|host| self.watch_host(host.clone()));
        tokio::select! {
            _ = futures_util::future::join_all(watchers) => {}
            () = cancellation.cancelled() => {}
        }
    }

    /// Scans `host` periodically while something wants it, and once for each request otherwise.
    async fn watch_host(&self, host: RemoteHost) {
        let Some(scans) = self.scans.get(&host) else {
            return;
        };
        let mut requests = self.requests.subscribe();
        let mut wanted = scans.demand.subscribe();
        let timers = self.timer_divisor;
        let mut delays = RetryDelay::new(
            timers.divide(LISTING_INTERVAL),
            timers.divide(LISTING_DELAY_MAX),
        );
        let mut requested = false;
        loop {
            if !requested && !scans.demand.is_wanted() {
                tokio::select! {
                    () = demand::arrived(&mut wanted) => {}
                    Ok(()) = requests.changed() => {}
                }
            }
            requests.borrow_and_update();
            let (started, running) = {
                let _host_operation = self.lock_host_operation(&host).await;
                let started = Instant::now();
                let listing = self.scan_host(&host, scans).await;
                let running = matches!(listing, RemoteHostListing::Running(_));
                self.store_listing(&host, listing);
                (started, running)
            };
            let delay = delays.after(running);
            let spacing = tokio::select! {
                () = tokio::time::sleep(delay.saturating_sub(started.elapsed())) => None,
                Ok(()) = requests.changed() => {
                    Some(timers.divide(REQUESTED_LISTING_SPACING_MIN))
                }
                () = scans.rescans.notified(), if running => {
                    Some(timers.divide(TITLE_SCAN_SPACING_MIN))
                }
            };
            requested = spacing.is_some();
            if let Some(spacing) = spacing {
                tokio::time::sleep(spacing.saturating_sub(started.elapsed())).await;
            }
        }
    }

    /// Lists `host`'s panes, sharing them with its followers, and its sessions from them.
    async fn scan_host(&self, host: &RemoteHost, scans: &HostScans) -> RemoteHostListing {
        match self.client.scan_panes(host).await {
            Ok(panes) => {
                let sessions = listed_sessions(&panes);
                scans.panes.send_replace(Some(panes.into()));
                RemoteHostListing::Running(sessions)
            }
            Err(error) => {
                tracing::debug!(
                    %host,
                    error = format!("{error:#}"),
                    "listing remote tmux panes failed"
                );
                self.unreachable(host, format!("{error:#}"))
            }
        }
    }

    /// Why `host` did not answer, keeping the sessions it last listed for display.
    fn unreachable(&self, host: &RemoteHost, reason: String) -> RemoteHostListing {
        RemoteHostListing::Unreachable {
            reason,
            last_known_sessions: self
                .listings
                .borrow()
                .iter()
                .find(|state| &state.host == host)
                .map_or_default(|state| state.listing.sessions_last_known().to_vec()),
        }
    }

    fn store_listing(&self, host: &RemoteHost, listing: RemoteHostListing) {
        let observed_at = observation_time();
        self.listings.send_if_modified(|listings| {
            let Some(state) = listings.iter_mut().find(|state| &state.host == host) else {
                return false;
            };
            let connection_previous = state.connection;
            match &listing {
                RemoteHostListing::Running(_) => state.connection.observe_success(observed_at),
                RemoteHostListing::Unreachable { .. } => {
                    state.connection.observe_failure(observed_at);
                }
                RemoteHostListing::Pending => {}
            }
            // A refreshed `last_seen` is kept for the next publication without starting one.
            let changed = state.listing != listing
                || state.connection.differs_visibly_from(connection_previous);
            state.listing = listing;
            changed
        });
    }
}

/// The sessions a host's panes belong to, each once, in the order its tmux listed them.
fn listed_sessions(panes: &[TerminalPaneInspection]) -> Vec<SessionName> {
    let mut sessions: Vec<SessionName> = Vec::new();
    for pane in panes {
        if !sessions.contains(&pane.session_name) {
            sessions.push(pane.session_name.clone());
        }
    }
    sessions
}

pub(crate) fn observation_time() -> RemoteHostTime {
    let milliseconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| {
            i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX)
        });
    RemoteHostTime::from_unix_millis(milliseconds)
}

/// Reads `remote.hosts` and `remote.upstream` from the user's configuration, warning when the
/// hosts list `local_machine`, whose sessions there read as this machine's. A hermetic server
/// reads only an explicit `MIMUX_CONFIG`, and an unreadable configuration names no hosts.
pub(crate) fn configured_hosts(
    hermetic: bool,
    local_machine: &MachineName,
) -> mimux_infra::remote_hosts::RemoteHostsConfig {
    let override_path = std::env::var_os("MIMUX_CONFIG").filter(|path| !path.is_empty());
    if hermetic && override_path.is_none() {
        return mimux_infra::remote_hosts::RemoteHostsConfig::default();
    }
    let hosts = mimux_infra::remote_hosts::config_path(override_path)
        .and_then(|path| mimux_infra::remote_hosts::read(Path::new(&path)));
    let hosts = hosts.unwrap_or_else(|error| {
        tracing::error!(
            error = format!("{:#}", anyhow::Error::new(error)),
            "ignoring configured remote hosts"
        );
        mimux_infra::remote_hosts::RemoteHostsConfig::default()
    });
    if hosts.hosts.contains(local_machine.as_remote_host()) {
        tracing::warn!(
            host = %local_machine,
            "`remote.hosts` lists this machine's own `remote.name`; its sessions there read as \
             this machine's"
        );
    }
    hosts
}

/// This machine's name, `remote.name` in the configuration, which names its saved tabs and agent
/// threads on every machine; hermetic servers read only the file `MIMUX_CONFIG` names. The server
/// refuses to start without it.
pub(crate) fn configured_machine_name(hermetic: bool) -> anyhow::Result<MachineName> {
    let override_path = std::env::var_os("MIMUX_CONFIG").filter(|path| !path.is_empty());
    if hermetic && override_path.is_none() {
        anyhow::bail!(
            "a hermetic server reads `remote.name` only from the configuration MIMUX_CONFIG names; \
             set MIMUX_CONFIG to a config.toml that names this machine under `[remote]`"
        );
    }
    let path = mimux_infra::remote_hosts::config_path(override_path)?;
    mimux_infra::remote_hosts::read_name(&path)?.ok_or_else(|| {
        anyhow::anyhow!(
            "`remote.name` is missing from `{}`; name this machine under `[remote]` as its \
             peers' SSH aliases call it, such as `name = \"tower\"`",
            path.display()
        )
    })
}

#[cfg(test)]
mod tests {
    use mimux_models::terminal_activity::TerminalPaneId;

    use super::*;

    fn pane(id: u32, session: &str) -> TerminalPaneInspection {
        TerminalPaneInspection {
            session_name: SessionName::try_new(session.to_owned()).unwrap(),
            pane_id: TerminalPaneId::new(id),
            foreground_process_name: "zsh".to_owned(),
            displayed: true,
            title: String::new(),
        }
    }

    #[test]
    fn a_hosts_listing_names_each_session_its_panes_belong_to_once() {
        let panes = [
            pane(1, "atlas"),
            pane(2, "atlas"),
            pane(3, "notes"),
            pane(4, "atlas-2"),
        ];
        let names: Vec<_> = listed_sessions(&panes)
            .iter()
            .map(|session| session.as_ref().to_owned())
            .collect();
        assert_eq!(names, ["atlas", "notes", "atlas-2"]);
        assert_eq!(listed_sessions(&[]), []);
    }

    #[test]
    fn an_unavailable_host_is_listed_less_often_down_to_every_two_minutes() {
        let mut delays = RetryDelay::new(LISTING_INTERVAL, LISTING_DELAY_MAX);
        let waits: Vec<_> = [false, false, false, false, false, true]
            .into_iter()
            .map(|running| delays.after(running).as_secs())
            .collect();
        assert_eq!(waits, [15, 30, 60, 120, 120, 15]);
    }
}
