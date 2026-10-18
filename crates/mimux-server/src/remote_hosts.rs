//! The configured hosts' tmux sessions, listed over SSH while the server runs.

use std::{
    path::Path,
    sync::Arc,
    time::{Duration, Instant},
};

use mimux_application::{
    ports::RemoteHostClient as _,
    profile_terminal_tabs::close_ended_remote_terminal_tabs::{self, CloseEndedRemoteTerminalTabs},
};
use mimux_infra::ssh::SshRemoteHosts;
use mimux_models::{RemoteHost, RemoteHostListing, RemoteHostSessions, SessionName};
use tokio::sync::watch;
use tokio_util::sync::CancellationToken;

use crate::state::{CommittedChange, CommittedChanges};

/// Keeps listings, and with them a shared SSH connection, fresh between requests.
const LISTING_INTERVAL: Duration = Duration::from_secs(15);
const LISTING_DELAY_MAX: Duration = Duration::from_mins(5);
/// Spaces requested listings so frequent session lists cannot flood a host with connections.
const REQUESTED_LISTING_SPACING_MIN: Duration = Duration::from_secs(3);

#[derive(Clone)]
pub(crate) struct RemoteHosts {
    configured: Arc<[RemoteHost]>,
    listings: watch::Sender<Vec<RemoteHostSessions>>,
    requests: watch::Sender<()>,
    pub(crate) client: SshRemoteHosts,
}

impl RemoteHosts {
    pub(crate) fn new(configured: Vec<RemoteHost>, client: SshRemoteHosts) -> Self {
        let listings = configured
            .iter()
            .map(|host| RemoteHostSessions {
                host: host.clone(),
                listing: RemoteHostListing::Pending,
            })
            .collect();
        Self {
            configured: configured.into(),
            listings: watch::Sender::new(listings),
            requests: watch::Sender::new(()),
            client,
        }
    }

    pub(crate) fn configured(&self) -> &[RemoteHost] {
        &self.configured
    }

    /// Each configured host's latest listing, in configuration order.
    pub(crate) fn snapshot(&self) -> Vec<RemoteHostSessions> {
        self.listings.borrow().clone()
    }

    /// Lists every host again soon, whatever its wait.
    pub(crate) fn request_listing(&self) {
        self.requests.send_replace(());
    }

    /// Counts sessions created on a host as running until its next listing.
    pub(crate) fn record_created(&self, host: &RemoteHost, sessions: &[SessionName]) {
        self.listings.send_modify(|listings| {
            let running = listings
                .iter_mut()
                .find(|state| &state.host == host)
                .and_then(|state| match &mut state.listing {
                    RemoteHostListing::Running(running) => Some(running),
                    RemoteHostListing::Pending | RemoteHostListing::Unreachable { .. } => None,
                });
            if let Some(running) = running {
                running.extend(
                    sessions
                        .iter()
                        .filter(|session| !running.contains(session))
                        .cloned()
                        .collect::<Vec<_>>(),
                );
            }
        });
    }

    /// Counts a session deleted on a host as ended until its next listing.
    pub(crate) fn record_deleted(&self, host: &RemoteHost, session: &SessionName) {
        self.listings.send_modify(|listings| {
            let running = listings
                .iter_mut()
                .filter(|state| &state.host == host)
                .filter_map(|state| match &mut state.listing {
                    RemoteHostListing::Running(running) => Some(running),
                    RemoteHostListing::Pending | RemoteHostListing::Unreachable { .. } => None,
                });
            for running in running {
                running.retain(|running| running != session);
            }
        });
    }

    /// Lists each host until cancelled, closing saved tabs of the numbered sessions a listing no
    /// longer shows.
    pub(crate) async fn run(
        self,
        database: sqlx::SqlitePool,
        committed_changes: CommittedChanges,
        cancellation: CancellationToken,
    ) {
        let watchers = self
            .configured
            .iter()
            .map(|host| self.watch_host(host.clone(), &database, &committed_changes));
        tokio::select! {
            _ = futures_util::future::join_all(watchers) => {}
            () = cancellation.cancelled() => {}
        }
    }

    async fn watch_host(
        &self,
        host: RemoteHost,
        database: &sqlx::SqlitePool,
        committed_changes: &CommittedChanges,
    ) {
        let mut requests = self.requests.subscribe();
        let mut delay = LISTING_INTERVAL;
        loop {
            let started = Instant::now();
            let listing = self.list_host(&host, database, committed_changes).await;
            delay = if matches!(listing, RemoteHostListing::Running(_)) {
                LISTING_INTERVAL
            } else {
                delay.saturating_mul(2).min(LISTING_DELAY_MAX)
            };
            self.store_listing(&host, listing);
            tokio::select! {
                () = tokio::time::sleep(delay) => {}
                Ok(()) = requests.changed() => {
                    tokio::time::sleep(
                        REQUESTED_LISTING_SPACING_MIN.saturating_sub(started.elapsed()),
                    )
                    .await;
                }
            }
        }
    }

    async fn list_host(
        &self,
        host: &RemoteHost,
        database: &sqlx::SqlitePool,
        committed_changes: &CommittedChanges,
    ) -> RemoteHostListing {
        let sessions = match self.client.list_sessions(host).await {
            Ok(sessions) => sessions,
            Err(error) => {
                tracing::debug!(%host, error = format!("{error:#}"), "listing remote tmux sessions failed");
                return RemoteHostListing::Unreachable {
                    reason: format!("{error:#}"),
                };
            }
        };
        let closed = close_ended_remote_terminal_tabs::execute(
            CloseEndedRemoteTerminalTabs {
                host: host.clone(),
                running: &sessions,
            },
            database,
        )
        .await;
        match closed {
            Ok(true) => committed_changes.publish(CommittedChange::ProjectTerminalTabs),
            Ok(false) => {}
            Err(error) => tracing::warn!(
                %host,
                error = format!("{error:#}"),
                "closing ended remote terminal tabs failed"
            ),
        }
        RemoteHostListing::Running(sessions)
    }

    fn store_listing(&self, host: &RemoteHost, listing: RemoteHostListing) {
        self.listings.send_if_modified(|listings| {
            let Some(state) = listings.iter_mut().find(|state| &state.host == host) else {
                return false;
            };
            let changed = state.listing != listing;
            state.listing = listing;
            changed
        });
    }
}

/// Reads `remote.hosts` from the user's configuration. A hermetic server reads only an explicit
/// `MIMUX_CONFIG`, and an unreadable configuration names no hosts.
pub(crate) fn configured_hosts(hermetic: bool) -> Vec<RemoteHost> {
    let override_path = std::env::var_os("MIMUX_CONFIG").filter(|path| !path.is_empty());
    if hermetic && override_path.is_none() {
        return Vec::new();
    }
    let hosts = mimux_infra::remote_hosts::config_path(override_path)
        .and_then(|path| mimux_infra::remote_hosts::read(Path::new(&path)));
    hosts.unwrap_or_else(|error| {
        tracing::error!(
            error = format!("{:#}", anyhow::Error::new(error)),
            "ignoring configured remote hosts"
        );
        Vec::new()
    })
}
