//! Scans the configured hosts whose sessions clients subscribe to, each in its own task, so a slow
//! or failing host delays neither this machine's activity nor another host's.

use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::Duration,
};

use mimux_application::{
    ports::terminal_activity_client::TerminalActivityClient,
    terminal::inspect_terminal_activity::{self, InspectTerminalActivity},
};
use mimux_models::{
    RemoteHost, RemoteHostListing, RemoteHostSessions,
    terminal_activity::{TerminalActivitySession, TerminalSessionScan, TerminalTitle},
};
use tokio::{
    sync::{Notify, watch},
    task::{JoinHandle, JoinSet},
};
use tokio_util::sync::CancellationToken;

/// Spaces a host's periodic scans, each an `ssh` connection unless the user's SSH configuration
/// shares one.
const SCAN_INTERVAL: Duration = Duration::from_secs(5);
const SCAN_DELAY_MAX: Duration = Duration::from_mins(1);
/// Spaces the rescans that observed title changes request, since a program may animate its title.
const TITLE_SCAN_SPACING_MIN: Duration = Duration::from_secs(1);

/// The configured hosts' listings, which tell which hosts run, and the client reaching each.
pub(crate) struct RemoteActivitySources<F> {
    pub(crate) listings: watch::Receiver<Vec<RemoteHostSessions>>,
    pub(crate) clients: F,
}

/// Doubles a wait after each failed attempt, up to a cap, and returns to its initial wait after a
/// success.
#[derive(Clone, Copy, Debug)]
pub(super) struct RetryDelay {
    initial: Duration,
    max: Duration,
    next: Duration,
}

impl RetryDelay {
    pub(super) const fn new(initial: Duration, max: Duration) -> Self {
        Self {
            initial,
            max,
            next: initial,
        }
    }

    /// How long to wait after an attempt.
    pub(super) fn after(&mut self, succeeded: bool) -> Duration {
        if succeeded {
            self.next = self.initial;
            return self.initial;
        }
        let delay = self.next;
        self.next = self.next.saturating_mul(2).min(self.max);
        delay
    }
}

/// One host's scanning task and the client its sessions' observers use.
pub(super) struct RemoteHostScanner<R> {
    pub(super) client: Arc<R>,
    /// Observers report title updates here, so the host is rescanned soon after.
    pub(super) title_updates: Arc<Notify>,
    cancellation: CancellationToken,
    task: JoinHandle<()>,
    scans: watch::Receiver<Option<TerminalSessionScan>>,
    /// The host's latest successful scan.
    latest: Option<TerminalSessionScan>,
}

impl<R> RemoteHostScanner<R> {
    pub(super) const fn latest(&self) -> Option<&TerminalSessionScan> {
        self.latest.as_ref()
    }
}

/// Scans each subscribed host that its latest listing shows running.
pub(super) struct RemoteActivity<F, R> {
    clients: F,
    listings: watch::Receiver<Vec<RemoteHostSessions>>,
    listings_open: bool,
    scanners: HashMap<RemoteHost, RemoteHostScanner<R>>,
    /// Scanning tasks report each successful scan here.
    pub(super) scanned: Arc<Notify>,
}

impl<F, R> RemoteActivity<F, R>
where
    F: Fn(RemoteHost) -> R,
    R: TerminalActivityClient,
{
    pub(super) fn new(sources: RemoteActivitySources<F>) -> Self {
        Self {
            clients: sources.clients,
            listings: sources.listings,
            listings_open: true,
            scanners: HashMap::new(),
            scanned: Arc::new(Notify::new()),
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

    pub(super) fn scanner(&self, host: &RemoteHost) -> Option<&RemoteHostScanner<R>> {
        self.scanners.get(host)
    }

    /// Whether the latest scan of the session's host lists it.
    pub(super) fn lists(&self, session: &TerminalActivitySession) -> bool {
        session
            .host()
            .and_then(|host| self.scanners.get(host)?.latest())
            .is_some_and(|scan| scan.foregrounds(session.name()).is_some())
    }

    pub(super) fn title(&self, session: &TerminalActivitySession) -> Option<TerminalTitle> {
        let scan = self.scanners.get(session.host()?)?.latest()?;
        scan.title(session.name()).cloned()
    }

    /// Scans exactly the subscribed hosts whose latest listing runs, and takes each scanner's
    /// latest scan.
    pub(super) async fn sync_scanners<'a>(
        &mut self,
        subscribed: impl IntoIterator<Item = &'a RemoteHost>,
    ) {
        let wanted = hosts_to_scan(&self.listings.borrow_and_update(), subscribed);
        let stopped: Vec<_> = self
            .scanners
            .keys()
            .filter(|host| !wanted.contains(*host))
            .cloned()
            .collect();
        stop_scanners(stopped.iter().filter_map(|host| self.scanners.remove(host))).await;
        for host in wanted {
            self.scanners
                .entry(host)
                .or_insert_with_key(|host| start_scanner(&self.clients, host, &self.scanned));
        }
        for scanner in self.scanners.values_mut() {
            if scanner.scans.has_changed().unwrap_or(false) {
                scanner
                    .latest
                    .clone_from(&scanner.scans.borrow_and_update());
            }
        }
    }

    pub(super) async fn stop(&mut self) {
        stop_scanners(self.scanners.drain().map(|(_, scanner)| scanner)).await;
    }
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

fn start_scanner<R: TerminalActivityClient>(
    clients: &impl Fn(RemoteHost) -> R,
    host: &RemoteHost,
    scanned: &Arc<Notify>,
) -> RemoteHostScanner<R> {
    let client = Arc::new(clients(host.clone()));
    let cancellation = CancellationToken::new();
    let title_updates = Arc::new(Notify::new());
    let (scans_sender, scans) = watch::channel(None);
    let task = tokio::spawn(scan_host(
        client.clone(),
        host.clone(),
        scans_sender,
        scanned.clone(),
        title_updates.clone(),
        cancellation.clone(),
    ));
    RemoteHostScanner {
        client,
        title_updates,
        cancellation,
        task,
        scans,
        latest: None,
    }
}

/// Publishes each successful scan of `host` until cancelled, backing off while scans fail.
async fn scan_host(
    client: Arc<impl TerminalActivityClient>,
    host: RemoteHost,
    scans: watch::Sender<Option<TerminalSessionScan>>,
    scanned: Arc<Notify>,
    title_updates: Arc<Notify>,
    cancelled: CancellationToken,
) {
    let mut delays = RetryDelay::new(SCAN_INTERVAL, SCAN_DELAY_MAX);
    let mut failing = false;
    loop {
        let result = tokio::select! {
            () = cancelled.cancelled() => return,
            result = inspect_terminal_activity::execute(InspectTerminalActivity, &*client) => result,
        };
        match result {
            Ok(scan) => {
                failing = false;
                scans.send_replace(Some(scan));
                scanned.notify_one();
            }
            Err(error) => {
                if !failing {
                    tracing::warn!(%host, %error, "remote terminal activity inspection failed");
                }
                failing = true;
            }
        }
        let delay = delays.after(!failing);
        tokio::select! {
            () = cancelled.cancelled() => return,
            () = tokio::time::sleep(delay) => {}
            () = title_updates.notified(), if !failing => {
                tokio::select! {
                    () = cancelled.cancelled() => return,
                    () = tokio::time::sleep(TITLE_SCAN_SPACING_MIN) => {}
                }
            }
        }
    }
}

async fn stop_scanners<R>(scanners: impl Iterator<Item = RemoteHostScanner<R>>) {
    let mut stopping = JoinSet::new();
    for scanner in scanners {
        scanner.cancellation.cancel();
        stopping.spawn(async move {
            let _ = scanner.task.await;
        });
    }
    while stopping.join_next().await.is_some() {}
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

    #[test]
    fn retries_back_off_until_a_success_and_stop_growing_at_their_cap() {
        let seconds = Duration::from_secs;
        let mut delays = RetryDelay::new(seconds(2), seconds(10));
        let waits: Vec<_> = [false, false, false, false, true, false, true, true]
            .into_iter()
            .map(|succeeded| delays.after(succeeded).as_secs())
            .collect();
        assert_eq!(waits, [2, 4, 8, 10, 2, 2, 2, 2]);
    }
}
