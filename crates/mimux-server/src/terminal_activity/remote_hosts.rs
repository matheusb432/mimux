//! Follows the scans of the configured hosts whose sessions clients subscribe to. The host
//! monitor runs each host's scan in its own task, so a slow or failing host delays neither this
//! machine's activity nor another host's, and the same scan lists the host's sessions.

use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use mimux_application::{
    ports::terminal_activity_client::HostActivityClient, terminal::inspect_terminal_activity,
};
use mimux_models::{
    HostSession, RemoteHost, RemoteHostListing, RemoteHostSessions,
    terminal_activity::{
        TerminalActivitySession, TerminalActivitySubscriptions, TerminalSessionScan, TerminalTitle,
        TerminalTool,
    },
};
use tokio::{sync::Notify, task::JoinHandle};

use super::host_feed::{HostFeed, RemoteSessionClient};
use crate::remote_hosts::{HostPanes, HostScanFollower, RemoteHosts};

/// The configured hosts, whose monitor scans and lists them, and the client reaching each.
pub(crate) struct RemoteActivitySources<F> {
    pub(crate) hosts: RemoteHosts,
    pub(crate) clients: F,
}

/// One followed host's scans, its activity stream, and the client its sessions' observers use.
pub(super) struct RemoteHostScanner {
    pub(super) client: Arc<RemoteSessionClient>,
    feed: HostFeed,
    /// Observers report title updates here, so the host is rescanned soon after.
    pub(super) title_updates: Arc<Notify>,
    follower: HostScanFollower,
    /// Wakes the monitor for each of the host's scans.
    forwarding: JoinHandle<()>,
    /// The host's latest successful scan while its listing runs.
    latest: Option<TerminalSessionScan>,
}

impl RemoteHostScanner {
    pub(super) const fn latest(&self) -> Option<&TerminalSessionScan> {
        self.latest.as_ref()
    }
}

/// Follows each subscribed host, and the scans of those whose latest listing runs.
pub(super) struct RemoteActivity<F> {
    clients: F,
    hosts: RemoteHosts,
    listings: tokio::sync::watch::Receiver<Vec<RemoteHostSessions>>,
    listings_open: bool,
    scanners: HashMap<RemoteHost, RemoteHostScanner>,
    /// Each followed host's new scans are reported here.
    pub(super) scanned: Arc<Notify>,
    /// Each followed host's stream announces what it reports here.
    activity_changes: Arc<Notify>,
}

impl<F, R> RemoteActivity<F>
where
    F: Fn(RemoteHost) -> R,
    R: HostActivityClient,
{
    pub(super) fn new(sources: RemoteActivitySources<F>, activity_changes: Arc<Notify>) -> Self {
        Self {
            clients: sources.clients,
            listings: sources.hosts.subscribe(),
            hosts: sources.hosts,
            listings_open: true,
            scanners: HashMap::new(),
            scanned: Arc::new(Notify::new()),
            activity_changes,
        }
    }

    /// Waits for the hosts' next listing, or forever once listings end.
    pub(super) async fn listings_changed(&mut self) {
        if !self.listings_open {
            return std::future::pending().await;
        }
        if self.listings.changed().await.is_err() {
            self.listings_open = false;
        }
    }

    pub(super) fn scanner(&self, host: &RemoteHost) -> Option<&RemoteHostScanner> {
        self.scanners.get(host)
    }

    /// Whether the latest scan of the session's host lists it.
    pub(super) fn lists(&self, session: &TerminalActivitySession) -> bool {
        session
            .host()
            .and_then(|host| self.scanners.get(host)?.latest())
            .is_some_and(|scan| scan.foregrounds(session.name()).is_some())
    }

    /// The title the host's stream reports for the session, or else its latest scan's.
    pub(super) fn title(&self, session: &TerminalActivitySession) -> Option<TerminalTitle> {
        let scanner = self.scanners.get(session.host()?)?;
        if let Some(activity) = scanner.feed.activity(session) {
            return activity.title;
        }
        scanner.latest()?.title(session.name()).cloned()
    }

    /// The tool the host's stream reports in front of the session, or else its latest scan's.
    pub(super) fn tool(&self, session: &TerminalActivitySession) -> Option<TerminalTool> {
        let scanner = self.scanners.get(session.host()?)?;
        if let Some(activity) = scanner.feed.activity(session) {
            return activity.tool;
        }
        scanner.latest()?.tool(session.name())
    }

    /// Has each host's stream follow its `desired` sessions, and one session a subscriber shows
    /// there among `viewed`.
    pub(super) fn follow_sessions<'a>(
        &self,
        desired: &HashSet<TerminalActivitySession>,
        viewed: impl IntoIterator<Item = &'a TerminalActivitySession>,
    ) {
        let viewed: Vec<_> = viewed.into_iter().collect();
        for (host, scanner) in &self.scanners {
            let on_host = |session: &&TerminalActivitySession| session.host() == Some(host);
            let mut sessions: Vec<HostSession> = desired
                .iter()
                .filter(on_host)
                .map(|session| HostSession::local(session.name().clone()))
                .collect();
            sessions.sort_by(|left, right| left.name().as_ref().cmp(right.name().as_ref()));
            let shown = viewed
                .iter()
                .copied()
                .filter(on_host)
                .min_by(|left, right| left.name().as_ref().cmp(right.name().as_ref()))
                .map(|session| HostSession::local(session.name().clone()));
            scanner
                .feed
                .subscribe(TerminalActivitySubscriptions::from_sessions(
                    &sessions,
                    shown.as_ref(),
                ));
        }
    }

    /// Follows exactly the subscribed hosts, which keeps them scanned, and takes the latest scan
    /// of each whose latest listing runs.
    pub(super) async fn sync_scanners<'a>(
        &mut self,
        subscribed: impl IntoIterator<Item = &'a RemoteHost>,
    ) {
        let subscribed: HashSet<&RemoteHost> = subscribed.into_iter().collect();
        let stopped: Vec<_> = self
            .scanners
            .keys()
            .filter(|host| !subscribed.contains(host))
            .cloned()
            .collect();
        stop_scanners(stopped.iter().filter_map(|host| self.scanners.remove(host))).await;
        for host in &subscribed {
            if self.scanners.contains_key(*host) {
                continue;
            }
            if let Some(scanner) = start_scanner(
                &self.clients,
                &self.hosts,
                host,
                &self.scanned,
                &self.activity_changes,
            ) {
                self.scanners.insert((*host).clone(), scanner);
            }
        }
        let running = hosts_to_scan(&self.listings.borrow_and_update(), subscribed);
        for (host, scanner) in &mut self.scanners {
            if !running.contains(host) {
                scanner.latest = None;
                continue;
            }
            if scanner.latest.is_none() || scanner.follower.panes.has_changed().unwrap_or(false) {
                let panes = scanner.follower.panes.borrow_and_update().clone();
                scanner.latest = panes.and_then(|panes| activity_scan(host, &panes));
            }
        }
    }

    pub(super) async fn stop(&mut self) {
        stop_scanners(self.scanners.drain().map(|(_, scanner)| scanner)).await;
    }
}

/// The activity of `host`'s panes; none when a session name exceeds the activity protocol's limit.
fn activity_scan(host: &RemoteHost, panes: &HostPanes) -> Option<TerminalSessionScan> {
    inspect_terminal_activity::scan_from_panes(panes.to_vec())
        .inspect_err(|error| tracing::debug!(%host, %error, "remote panes have no activity scan"))
        .ok()
}

/// The hosts with subscribed sessions whose latest listing succeeded; a host that stopped
/// answering, or that no listing reached yet, is left alone.
fn hosts_to_scan<'a>(
    listings: &[RemoteHostSessions],
    subscribed: impl IntoIterator<Item = &'a RemoteHost>,
) -> HashSet<RemoteHost> {
    let subscribed: HashSet<_> = subscribed.into_iter().collect();
    listings
        .iter()
        .filter(|state| {
            subscribed.contains(&state.host)
                && matches!(state.listing, RemoteHostListing::Running(_))
        })
        .map(|state| state.host.clone())
        .collect()
}

/// Follows `host`'s scans and activity stream, or `None` for a host that is not configured.
fn start_scanner<R: HostActivityClient>(
    clients: &impl Fn(RemoteHost) -> R,
    hosts: &RemoteHosts,
    host: &RemoteHost,
    scanned: &Arc<Notify>,
    activity_changes: &Arc<Notify>,
) -> Option<RemoteHostScanner> {
    let follower = hosts.follow_scans(host)?;
    let mut panes = follower.panes.clone();
    let scanned = Arc::clone(scanned);
    let forwarding = tokio::spawn(async move {
        while panes.changed().await.is_ok() {
            scanned.notify_one();
        }
    });
    let feed = HostFeed::start(
        Arc::new(clients(host.clone())),
        host.clone(),
        hosts.timer_divisor(),
        Arc::clone(activity_changes),
    );
    Some(RemoteHostScanner {
        client: Arc::new(feed.session_client()),
        feed,
        title_updates: Arc::clone(&follower.rescans),
        follower,
        forwarding,
        latest: None,
    })
}

async fn stop_scanners(scanners: impl Iterator<Item = RemoteHostScanner>) {
    for scanner in scanners {
        scanner.forwarding.abort();
        let _ = scanner.forwarding.await;
        scanner.feed.stop().await;
    }
}

#[cfg(test)]
mod tests {
    use mimux_models::SessionName;

    use super::*;

    fn host(name: &str) -> RemoteHost {
        RemoteHost::try_new(name.to_owned()).unwrap()
    }

    #[test]
    fn only_subscribed_hosts_whose_listing_runs_are_scanned() {
        let listing = |name: &str, listing| RemoteHostSessions {
            host: host(name),
            listing,
            connection: mimux_models::RemoteHostConnection::default(),
            wake: mimux_models::RemoteHostWake::default(),
            wakeable_hosts: Vec::new(),
        };
        let listings = [
            listing(
                "notebook",
                RemoteHostListing::Running(vec![SessionName::try_new("work".to_owned()).unwrap()]),
            ),
            listing("studio", RemoteHostListing::Running(Vec::new())),
            listing(
                "rig",
                RemoteHostListing::Unreachable {
                    cause: mimux_models::RemoteHostUnavailableCause::NotAnswering,
                    reason: "cannot reach rig".to_owned(),
                    last_known_sessions: Vec::new(),
                },
            ),
            listing("lab", RemoteHostListing::Pending),
        ];
        let subscribed = [
            host("notebook"),
            host("rig"),
            host("lab"),
            host("elsewhere"),
        ];
        assert_eq!(
            hosts_to_scan(&listings, &subscribed),
            HashSet::from([host("notebook")])
        );
    }
}
