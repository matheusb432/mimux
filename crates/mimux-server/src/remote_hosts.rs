//! The configured hosts' sessions, listed over SSH by each host's own Mimux while something wants
//! them.
//!
//! One command lists every pane of a host's sessions: it tells which sessions the host runs and,
//! for the activity monitor, what each shows. Each host's watcher keeps that command running on
//! one connection and asks it again for each scan, so a scan of a host that answers opens no
//! login session there. A host is scanned often while a client follows the
//! listings or the activity of one of its sessions, at a low rate otherwise, so its last answer
//! stays known, and once for each request. While this box's Tailscale holds a host's machine as
//! gone, by its offline flag or, while it lists the machine online, by two pings in a row that got
//! no reply while this box's own link to the tailnet worked, and
//! the host did not answer its last contact, it is scanned only when someone asks to try it, it
//! shows a sign of life, its machine answers on the local network or a later ping, or the skip has
//! lasted the longest wait between attempts. A host that announced it goes down is held the same
//! way, and for a few seconds after its announcement it is not tried at all and what contact
//! started by then finds is ignored, since its machine answers until it suspends. A host that does
//! not answer is classified from Tailscale, a Tailscale ping, a local network probe, and how its
//! `ssh` failed.

use std::{
    collections::HashMap,
    num::NonZeroU32,
    path::Path,
    sync::Arc,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use mimux_application::ports::terminal_activity_client::TerminalPaneInspection;
use mimux_infra::ssh::{SshPaneListing, SshRemoteHosts};
use mimux_models::{
    MachineName, RemoteHost, RemoteHostConnection, RemoteHostFailureKind, RemoteHostLanProbe,
    RemoteHostListing, RemoteHostPowerChange, RemoteHostPowerChangeKind, RemoteHostPowerDown,
    RemoteHostSessions, RemoteHostSignOfLife, RemoteHostSignals, RemoteHostTailnetPing,
    RemoteHostTime, RemoteHostUnavailable, RemoteHostUnavailableCause, RemoteHostWake,
    RemoteHostWakeTargets, SessionName, connections::wake_relay::WakeRelayAddress,
    sleep_hold::SleepHolds,
};
use mimux_wire::terminal::pane_listing::TERMINAL_PANES_REQUEST_WAIT_MAX;
use tokio::sync::{Mutex, MutexGuard, Notify, watch};
use tokio_util::sync::CancellationToken;

use crate::{
    demand::{self, Demand, Interest},
    retry_delay::RetryDelay,
};

mod sign_of_life;
mod tailnet;
mod terminal_relay;
mod wake;

use sign_of_life::SignOfLifeSpacing;
use tailnet::{
    HostLanProbes, HostTailnet, HostTailnetPings, LAN_PROBE_SPACING_MIN, TAILNET_PING_SPACING_MIN,
    tailnet_turned,
};
pub(crate) use terminal_relay::RelayedTerminals;
pub(crate) use wake::tell_peers_wakeable_hosts;

/// Keeps listings fresh between requests.
const LISTING_INTERVAL: Duration = Duration::from_secs(15);
/// Keeps a host nobody follows known to answer, at one listing a minute.
const UNFOLLOWED_LISTING_INTERVAL: Duration = Duration::from_mins(1);
// A host's kept listing ends by itself once it waited `TERMINAL_PANES_REQUEST_WAIT_MAX` for a
// request, so the longest wait between listings of a host that answers stays well inside it; a
// host that does not answer keeps no listing.
const _: () =
    assert!(UNFOLLOWED_LISTING_INTERVAL.as_secs() * 2 < TERMINAL_PANES_REQUEST_WAIT_MAX.as_secs());
/// Caps the wait between listings of an unavailable host, whose attempts each cost a connection,
/// and how long Tailscale's word that a host's machine is gone holds off `ssh` attempts there.
const LISTING_DELAY_MAX: Duration = Duration::from_mins(2);
/// Spaces requested listings so frequent session lists cannot flood a host with connections.
const REQUESTED_LISTING_SPACING_MIN: Duration = Duration::from_secs(3);
/// Spaces the rescans that observed title changes request, since a program may animate its title.
const TITLE_SCAN_SPACING_MIN: Duration = Duration::from_secs(1);
/// How long after a host announced it goes down its answers say nothing of its return: logind holds
/// a sleep for what delays it, up to 5 s unless configured longer, and the machine answers until it
/// suspends.
const ANNOUNCED_DOWN_IGNORED_DURATION: Duration = Duration::from_secs(10);
/// How long after this box resumes from sleep a host that does not answer is tried again within
/// the requested spacing instead of its backoff, since this box's own network, and Tailscale's,
/// may still be coming up.
const RESUMED_RETRY_WINDOW: Duration = Duration::from_secs(30);

/// Divides the waits between attempts at configured hosts: their periodic listings, the backoff
/// of their retries, the spacing of requested attempts, and how long the answers of a host that
/// announced it goes down are ignored. Servers keep them whole unless a test shortens them.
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

/// One host's latest panes, who wants them kept current, and what else tells whether it answers.
struct HostScans {
    panes: watch::Sender<Option<HostPanes>>,
    demand: Demand,
    rescans: Arc<Notify>,
    tailnet: watch::Sender<HostTailnet>,
    lan_probes: HostLanProbes,
    tailnet_pings: HostTailnetPings,
    /// The latest sign of life that may wake the host's watcher.
    signs_of_life: watch::Sender<Option<RemoteHostSignOfLife>>,
    /// What the host announced last about going down, until it answers or announces it woke.
    announced: watch::Sender<Option<AnnouncedDown>>,
}

impl HostScans {
    /// Until when what contact with the host finds says nothing of its return, however it ends,
    /// while what the host announced holds it.
    fn contact_ignored_until(&self) -> Option<Instant> {
        let announced = *self.announced.borrow();
        announced.map(|announced| announced.contact_ignored_until)
    }

    /// Whether what contact that started at `contact_started_at` found says nothing of the host,
    /// which then was still going down, or had not announced it yet.
    fn ignores_contact(&self, contact_started_at: Instant) -> bool {
        self.contact_ignored_until()
            .is_some_and(|until| contact_started_at < until)
    }

    /// Resolves once contact with the host is heard, at once unless it announced it goes down just
    /// now.
    async fn wait_until_contact_is_heard(&self) {
        let mut announced = self.announced.subscribe();
        while let Some(until) = self.contact_ignored_until()
            && Instant::now() < until
        {
            tokio::time::timeout_at(until.into(), announced.changed())
                .await
                .ok();
        }
    }

    /// Hears contact with the host that starts from now on, whatever it announced.
    fn stop_ignoring_contact(&self) {
        let now = Instant::now();
        self.announced.send_modify(|announced| {
            *announced = announced.map(|announced| AnnouncedDown {
                contact_ignored_until: announced.contact_ignored_until.min(now),
                ..announced
            });
        });
    }

    /// Has a listing to store take `effect` on what the host announced; false, changing nothing,
    /// for what contact ignored since the announcement found.
    fn take_effect(&self, effect: AnnouncementEffect) -> bool {
        match effect {
            AnnouncementEffect::Announces(announced) => {
                self.announced.send_replace(Some(announced));
            }
            AnnouncementEffect::Keeps { contact_started_at }
            | AnnouncementEffect::Ends { contact_started_at }
                if self.ignores_contact(contact_started_at) =>
            {
                return false;
            }
            AnnouncementEffect::Keeps { .. } => {}
            AnnouncementEffect::Ends { .. } => {
                self.announced.send_replace(None);
            }
        }
        true
    }
}

/// A host's announcement that it goes down, dated when this server received it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct AnnouncedDown {
    down: RemoteHostPowerDown,
    at: RemoteHostTime,
    /// Until when contact that starts shows the host still going down rather than back.
    contact_ignored_until: Instant,
}

/// What storing a listing does to what its host announced about going down.
#[derive(Clone, Copy, Debug)]
enum AnnouncementEffect {
    /// The listing is the announcement itself.
    Announces(AnnouncedDown),
    /// Contact found the host still away.
    Keeps { contact_started_at: Instant },
    /// Contact found that the host answered since.
    Ends { contact_started_at: Instant },
}

/// Requests to list the hosts again soon; an attempt someone asked for, such as the user's retry,
/// also reaches a host Tailscale holds as gone.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) struct ListingRequests {
    attempts: u64,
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
    requests: watch::Sender<ListingRequests>,
    scans: Arc<HashMap<RemoteHost, HostScans>>,
    timer_divisor: RemoteHostTimerDivisor,
    wake_targets: Arc<RemoteHostWakeTargets>,
    wake_relay: Option<WakeRelayAddress>,
    local_networks: mimux_infra::local_networks::LocalNetworkSource,
    /// When this box last resumed from sleep, since this server started.
    resumed_at: watch::Sender<Option<Instant>>,
    /// Where the hosts' home addresses are kept between runs.
    home_address_file: Option<mimux_infra::remote_host_home_addresses::RemoteHostHomeAddressFile>,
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
                wake: RemoteHostWake::default(),
                wakeable_hosts: Vec::new(),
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
                    tailnet: watch::Sender::new(HostTailnet::default()),
                    lan_probes: HostLanProbes::default(),
                    tailnet_pings: HostTailnetPings::default(),
                    signs_of_life: watch::Sender::new(None),
                    announced: watch::Sender::new(None),
                };
                (host, scans)
            })
            .collect();
        Self {
            configured: configured.into(),
            upstream: None,
            operations: Arc::new(operations),
            listings: watch::Sender::new(listings),
            requests: watch::Sender::new(ListingRequests::default()),
            scans: Arc::new(scans),
            timer_divisor: RemoteHostTimerDivisor::WHOLE,
            wake_targets: Arc::default(),
            wake_relay: None,
            local_networks: mimux_infra::local_networks::LocalNetworkSource::System,
            resumed_at: watch::Sender::new(None),
            home_address_file: None,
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

    /// Records what contact other than a scan, started at `contact_started_at`, observed.
    pub(crate) fn record_observation(
        &self,
        observation: RemoteHostSessions,
        contact_started_at: Instant,
    ) {
        self.store_listing(
            &observation.host,
            observation.listing,
            AnnouncementEffect::Ends { contact_started_at },
            None,
        );
    }

    /// Records that `host` did not answer an attempt other than a scan, started at
    /// `contact_started_at`, which failed as `failure`, as a failed scan would, probing the local
    /// network and pinging as it does, keeping the root cause of `error` as the host's reason
    /// without the contexts that name the attempt, and returns the refusal the updated listing
    /// gives; `None` for a host that is not configured.
    pub(crate) async fn record_unreachable(
        &self,
        host: &RemoteHost,
        contact_started_at: Instant,
        failure: RemoteHostFailureKind,
        error: &anyhow::Error,
    ) -> Option<RemoteHostUnavailable> {
        let scans = self.scans.get(host)?;
        if !scans.ignores_contact(contact_started_at) {
            let tailnet = *scans.tailnet.borrow();
            let probes = self.probe_silence(host, scans, failure, tailnet).await;
            self.store_unreachable(
                host,
                contact_started_at,
                error.root_cause().to_string(),
                Some(failure),
                tailnet,
                probes,
            );
        }
        self.listings
            .borrow()
            .iter()
            .find(|state| &state.host == host)
            .and_then(RemoteHostSessions::unavailable)
    }

    /// Records that `host` answered an attempt other than a scan, without publishing: clients
    /// show when a host last answered only once it stops, and a host listed as not answering
    /// waits for its next scan to read as answering.
    pub(crate) fn record_answer(&self, host: &RemoteHost) {
        let answered_at = observation_time();
        if let Some(scans) = self.scans.get(host) {
            scans.tailnet_pings.forget();
        }
        self.listings.send_if_modified(|listings| {
            if let Some(state) = listings.iter_mut().find(|state| &state.host == host)
                && !matches!(state.listing, RemoteHostListing::Unreachable { .. })
            {
                state.connection.observe_success(answered_at);
            }
            false
        });
    }

    /// Takes `sign` as evidence that `host` may answer again: a sign its own Mimux answered dates
    /// its last answer, and a host listed as not answering is tried soon, even while Tailscale
    /// holds it as gone, its backoff starting again. A host whose recent signs brought no answer
    /// waits out their growing spacing instead.
    pub(crate) fn observe_sign_of_life(&self, host: &RemoteHost, sign: RemoteHostSignOfLife) {
        if sign.proves_answer() {
            self.record_answer(host);
        }
        let Some(scans) = self.scans.get(host) else {
            return;
        };
        if self.holds_unavailable(host) {
            scans.signs_of_life.send_replace(Some(sign));
        }
    }

    /// Records what `host` announced about its power, dated now: going down holds it as not
    /// answering at once, for the announced cause, whatever contact started while it goes down
    /// finds, then without trying it until a sign of life or the longest wait between attempts,
    /// and starts a sleep record; waking ends the record and is a sign of life acted on at once.
    pub(crate) fn record_power_change(&self, host: &RemoteHost, kind: RemoteHostPowerChangeKind) {
        let Some(scans) = self.scans.get(host) else {
            return;
        };
        let change = RemoteHostPowerChange {
            kind,
            at: observation_time(),
        };
        match kind {
            RemoteHostPowerChangeKind::Down(down) => {
                let announced = AnnouncedDown {
                    down,
                    at: change.at,
                    contact_ignored_until: Instant::now()
                        + self.timer_divisor.divide(ANNOUNCED_DOWN_IGNORED_DURATION),
                };
                let listing = RemoteHostListing::Unreachable {
                    reason: announced_reason(host, down),
                    cause: down.cause(),
                    last_known_sessions: self.sessions_last_known(host),
                };
                let effect = AnnouncementEffect::Announces(announced);
                self.store_listing_with(host, listing, effect, |connection, _| {
                    connection.observe_power_change(change);
                });
                // Their answers date from before the announcement.
                scans.tailnet_pings.forget();
                scans.lan_probes.forget();
            }
            RemoteHostPowerChangeKind::Woke => {
                scans.announced.send_replace(None);
                self.listings
                    .send_if_modified(|listings| observe_woke(listings, host, change));
                self.observe_sign_of_life(host, RemoteHostSignOfLife::PowerAnnouncedAwake);
            }
        }
    }

    /// Records the hosts `host` says it can wake now, which clients name when this box cannot wake
    /// one of them.
    pub(crate) fn record_wakeable_hosts(&self, host: &RemoteHost, wakeable: Vec<RemoteHost>) {
        self.listings.send_if_modified(|listings| {
            listings
                .iter_mut()
                .find(|state| &state.host == host)
                .is_some_and(|state| {
                    let changed = state.wakeable_hosts != wakeable;
                    state.wakeable_hosts = wakeable;
                    changed
                })
        });
    }

    /// Records what `host` says holds its sleep off, which clients show beside its sessions.
    pub(crate) fn record_sleep_holds(&self, host: &RemoteHost, holds: SleepHolds) {
        self.listings.send_if_modified(|listings| {
            listings
                .iter_mut()
                .find(|state| &state.host == host)
                .is_some_and(|state| {
                    let recorded = state.connection.sleep_holds();
                    state.connection = state.connection.with_sleep_holds(holds);
                    recorded != holds
                })
        });
    }

    /// Takes this box's own resume as a sign of life of every host, since what it held about each
    /// may be stale, forgets each host's latest probes, which would read as recent, hears again
    /// a host that went down before this box slept, and has a host that does not
    /// answer soon after tried again within seconds, as this box's own network may not have
    /// been up yet.
    pub(crate) fn observe_resumed(&self) {
        self.resumed_at.send_replace(Some(Instant::now()));
        for host in self.configured.iter() {
            if let Some(scans) = self.scans.get(host) {
                scans.tailnet_pings.forget();
                scans.lan_probes.forget();
                scans.stop_ignoring_contact();
            }
            self.observe_sign_of_life(host, RemoteHostSignOfLife::ThisBoxWoke);
        }
    }

    fn sessions_last_known(&self, host: &RemoteHost) -> Vec<SessionName> {
        self.listings
            .borrow()
            .iter()
            .find(|state| &state.host == host)
            .map_or_default(|state| state.listing.sessions_last_known().to_vec())
    }

    /// Resolves once `host` lists as answering after a listing that held it as not answering,
    /// counting from the listing held when it is called; never for a host that is not configured
    /// or once the monitor has stopped.
    pub(crate) async fn answers_again(&self, host: &RemoteHost) {
        let mut listings = self.listings.subscribe();
        let listing_of = |listings: &[RemoteHostSessions]| {
            listings
                .iter()
                .find(|state| &state.host == host)
                .map(|state| state.listing.clone())
        };
        let Some(mut previous) = listing_of(&listings.borrow_and_update()) else {
            return std::future::pending().await;
        };
        while listings.changed().await.is_ok() {
            let Some(current) = listing_of(&listings.borrow_and_update()) else {
                break;
            };
            if current.answers_again_after(&previous) {
                return;
            }
            previous = current;
        }
        std::future::pending::<()>().await;
    }

    /// Whether `host` answered its last contact, whatever made it: the latest listing holds it as
    /// answering.
    fn answered_last_contact(&self, host: &RemoteHost) -> bool {
        self.listings.borrow().iter().any(|state| {
            &state.host == host && matches!(state.listing, RemoteHostListing::Running(_))
        })
    }

    /// Whether the latest listing holds `host` as not answering.
    pub(crate) fn holds_unavailable(&self, host: &RemoteHost) -> bool {
        self.listings.borrow().iter().any(|state| {
            &state.host == host && matches!(state.listing, RemoteHostListing::Unreachable { .. })
        })
    }

    /// Lists every host again soon, whatever its wait, except a host Tailscale holds as gone.
    pub(crate) fn request_listing(&self) {
        self.requests.send_modify(|_| {});
    }

    /// Tries every host again soon, whatever its wait, even one Tailscale holds as gone, as the
    /// user's retry does, or once contact with it is heard again after it announced it goes down.
    pub(crate) fn request_attempt(&self) {
        self.requests.send_modify(|requests| {
            requests.attempts = requests.attempts.wrapping_add(1);
        });
    }

    pub(crate) fn listing_requests(&self) -> watch::Receiver<ListingRequests> {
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

    /// Lists each host, and polls what Tailscale says of them and whether this box can wake each,
    /// until cancelled.
    pub(crate) async fn run(self, cancellation: CancellationToken) {
        let watchers = self
            .configured
            .iter()
            .map(|host| self.watch_host(host.clone(), self.client.pane_listing(host.clone())));
        tokio::select! {
            _ = futures_util::future::join_all(watchers) => {}
            () = self.poll_tailnet() => {}
            () = self.follow_local_networks() => {}
            () = cancellation.cancelled() => {}
        }
    }

    /// Scans `host` through `listing` often while something wants it, at a low rate otherwise, and
    /// soon after each request or sign of life, which also starts the backoff again, or after a
    /// failure soon after this box resumed; a sign that comes while its spacing is closed brings
    /// its scan once the spacing opens. While Tailscale holds its machine as gone and it did not
    /// answer its last contact, it is not scanned unless an attempt was asked for or a sign of life
    /// came, the machine answers on the local network, or the skip has lasted as long as the
    /// longest wait between attempts at a failing host. A scan due while the host goes down as it
    /// announced waits until contact with it is heard.
    async fn watch_host(&self, host: RemoteHost, mut listing: SshPaneListing) {
        let Some(scans) = self.scans.get(&host) else {
            return;
        };
        let mut requests = self.requests.subscribe();
        let mut attempts_seen = requests.borrow().attempts;
        let mut wanted = scans.demand.subscribe();
        let mut tailnet = scans.tailnet.subscribe();
        let mut signs_of_life = scans.signs_of_life.subscribe();
        let timers = self.timer_divisor;
        let mut delays = RetryDelay::new(
            timers.divide(LISTING_INTERVAL),
            timers.divide(LISTING_DELAY_MAX),
        );
        let mut sign_spacing = SignOfLifeSpacing::new(
            timers.divide(REQUESTED_LISTING_SPACING_MIN),
            timers.divide(LISTING_DELAY_MAX),
        );
        let skip_duration_max = timers.divide(LISTING_DELAY_MAX);
        let mut skipping_since: Option<Instant> = None;
        loop {
            scans.wait_until_contact_is_heard().await;
            let started = Instant::now();
            if signs_of_life.has_changed().unwrap_or(false) {
                hold_sign_of_life(&host, &mut signs_of_life, &mut sign_spacing);
            }
            let signed = sign_spacing.take(started);
            if signed {
                delays.reset();
            }
            let attempted = {
                let requests = requests.borrow_and_update();
                let attempted = requests.attempts != attempts_seen;
                attempts_seen = requests.attempts;
                attempted || signed
            };
            let observed = *tailnet.borrow_and_update();
            let skipped_for = skipping_since.map(|since| started.duration_since(since));
            let gone = HostGone::observed(scans, observed);
            let skipped = if skips_ssh(
                gone,
                attempted,
                self.answered_last_contact(&host),
                skipped_for,
                skip_duration_max,
            ) {
                self.skip_scan(&host, scans, gone).await
            } else {
                false
            };
            let running = if skipped {
                skipping_since.get_or_insert(started);
                false
            } else {
                skipping_since = None;
                self.scan_host(&host, scans, &mut listing).await
            };
            if running {
                sign_spacing.answered();
            } else if signed {
                sign_spacing.failed(started);
            }
            let backoff = delays.after(running);
            let offline = observed.tailnet.peer_offline();
            let spacing = loop {
                let followed = scans.demand.is_wanted();
                let wait = listing_wait(
                    backoff,
                    followed,
                    timers.divide(UNFOLLOWED_LISTING_INTERVAL),
                )
                .min(self.resumed_wait_max(running, started));
                break tokio::select! {
                    () = tokio::time::sleep(wait.saturating_sub(started.elapsed())) => None,
                    Ok(()) = requests.changed() => {
                        Some(timers.divide(REQUESTED_LISTING_SPACING_MIN))
                    }
                    () = scans.rescans.notified(), if running && followed => {
                        Some(timers.divide(TITLE_SCAN_SPACING_MIN))
                    }
                    () = tailnet_turned(&mut tailnet, offline) => {
                        Some(timers.divide(REQUESTED_LISTING_SPACING_MIN))
                    }
                    Ok(()) = signs_of_life.changed() => {
                        hold_sign_of_life(&host, &mut signs_of_life, &mut sign_spacing);
                        continue;
                    }
                    // A sign held back by its spacing brings its attempt once the spacing opens.
                    () = sign_of_life::spacing_opens(sign_spacing.opens_at()),
                        if sign_spacing.holds() =>
                    {
                        Some(timers.divide(REQUESTED_LISTING_SPACING_MIN))
                    }
                    // The first follower arriving or the last leaving changes the wait to a
                    // followed or an unfollowed host's.
                    () = demand::turned(&mut wanted, followed) => continue,
                };
            };
            if let Some(spacing) = spacing {
                tokio::time::sleep(spacing.saturating_sub(started.elapsed())).await;
            }
        }
    }

    /// The longest wait after an attempt at a host, started at `attempted`, that `running` says it
    /// answered or not, as [`ResumedRetries`] bounds it after this box resumed.
    fn resumed_wait_max(&self, running: bool, attempted: Instant) -> Duration {
        ResumedRetries {
            window: self.timer_divisor.divide(RESUMED_RETRY_WINDOW),
            spacing: self.timer_divisor.divide(REQUESTED_LISTING_SPACING_MIN),
        }
        .wait_max(running, *self.resumed_at.borrow(), attempted)
    }

    /// Lists `host`'s panes through `listing`, sharing them with its followers, and its sessions
    /// from them, or classifies why it did not answer from what Tailscale said once it failed;
    /// true when it answered and is heard.
    async fn scan_host(
        &self,
        host: &RemoteHost,
        scans: &HostScans,
        listing: &mut SshPaneListing,
    ) -> bool {
        let contact_started_at;
        let failed = {
            let _host_operation = self.lock_host_operation(host).await;
            contact_started_at = Instant::now();
            match listing.scan().await {
                Ok(panes) => {
                    let sessions = listed_sessions(&panes);
                    scans.panes.send_replace(Some(panes.into()));
                    return self.store_listing(
                        host,
                        RemoteHostListing::Running(sessions),
                        AnnouncementEffect::Ends { contact_started_at },
                        None,
                    );
                }
                Err(error) => error,
            }
        };
        tracing::debug!(
            %host,
            error = %failed,
            "listing remote tmux panes failed"
        );
        if scans.ignores_contact(contact_started_at) {
            return false;
        }
        let failure = failed.kind();
        // A scan that waited out a connect timeout began before the latest Tailscale poll.
        let tailnet = *scans.tailnet.borrow();
        let probes = self.probe_silence(host, scans, failure, tailnet).await;
        let _host_operation = self.lock_host_operation(host).await;
        self.store_unreachable(
            host,
            contact_started_at,
            failed.to_string(),
            Some(failure),
            tailnet,
            probes,
        );
        false
    }

    /// Holds `host` as gone without trying it, as it announced or Tailscale says, unless its
    /// machine answers on the local network, or, when only pings that got no reply hold it, a ping
    /// again once the last one is older than its spacing tells less than that; true when it did
    /// hold it.
    async fn skip_scan(&self, host: &RemoteHost, scans: &HostScans, gone: HostGone) -> bool {
        let contact_started_at = Instant::now();
        let tailnet = gone.tailnet;
        let held_by_ping = !gone.announced && tailnet.tailnet.peer_online();
        let (lan, tailnet_ping) = tokio::join!(self.probe_lan(host, scans, tailnet), async {
            if held_by_ping {
                self.ping_tailnet(scans, tailnet).await
            } else {
                None
            }
        });
        let ping_released = held_by_ping && tailnet_ping != Some(RemoteHostTailnetPing::NoReply);
        if lan == Some(RemoteHostLanProbe::Answered) || ping_released {
            return false;
        }
        let _host_operation = self.lock_host_operation(host).await;
        let reason = match *scans.announced.borrow() {
            Some(announced) => announced_reason(host, announced.down),
            None if held_by_ping => format!("{host} does not answer Tailscale's ping"),
            None => format!("Tailscale holds {host} as offline"),
        };
        self.store_unreachable(
            host,
            contact_started_at,
            reason,
            None,
            tailnet,
            SilenceProbes { lan, tailnet_ping },
        );
        true
    }

    /// Asks what tells a machine that is gone from one the network does not carry `ssh` to, after
    /// `failure`: the local network probe, and a Tailscale ping while Tailscale lists the machine
    /// online and the failure was silent, side by side.
    async fn probe_silence(
        &self,
        host: &RemoteHost,
        scans: &HostScans,
        failure: RemoteHostFailureKind,
        tailnet: HostTailnet,
    ) -> SilenceProbes {
        let (lan, tailnet_ping) = tokio::join!(
            async {
                if probes_lan(Some(failure), tailnet) {
                    self.probe_lan(host, scans, tailnet).await
                } else {
                    None
                }
            },
            async {
                if pings_tailnet(failure, tailnet) {
                    self.ping_tailnet(scans, tailnet).await
                } else {
                    None
                }
            },
        );
        SilenceProbes { lan, tailnet_ping }
    }

    /// Pings the host's machine at its Tailscale address, within the pings' spacing; `None`
    /// without an online machine to ping or when the ping could not run.
    async fn ping_tailnet(
        &self,
        scans: &HostScans,
        tailnet: HostTailnet,
    ) -> Option<RemoteHostTailnetPing> {
        let address = tailnet.ping_address?;
        scans
            .tailnet_pings
            .ping(
                address,
                self.timer_divisor.divide(TAILNET_PING_SPACING_MIN),
                scans.contact_ignored_until(),
            )
            .await
    }

    /// Probes the host's machine at the local address Tailscale gave, within the probes' spacing;
    /// `None` without one to probe.
    async fn probe_lan(
        &self,
        host: &RemoteHost,
        scans: &HostScans,
        tailnet: HostTailnet,
    ) -> Option<RemoteHostLanProbe> {
        let address = lan_probe_address(tailnet, self.wake_of(host))?;
        Some(
            scans
                .lan_probes
                .probe(
                    address,
                    self.timer_divisor.divide(LAN_PROBE_SPACING_MIN),
                    scans.contact_ignored_until(),
                )
                .await,
        )
    }

    /// Stores why `host` did not answer, keeping the sessions it last listed for display and
    /// dating the outage from its announcement, else from Tailscale's last sight of it while its
    /// evidence holds the machine as gone. A cause other than the announced one shows the machine
    /// answered since, which ends the announcement unless it ignores contact started at
    /// `contact_started_at`, and an answer at the host's address or on the local network outdates
    /// the latest ping.
    fn store_unreachable(
        &self,
        host: &RemoteHost,
        contact_started_at: Instant,
        reason: String,
        failure: Option<RemoteHostFailureKind>,
        tailnet: HostTailnet,
        probes: SilenceProbes,
    ) {
        let scans = self.scans.get(host);
        let machine_answered = failure.is_some_and(RemoteHostFailureKind::something_answered)
            || probes.lan == Some(RemoteHostLanProbe::Answered);
        if machine_answered && let Some(scans) = scans {
            scans.tailnet_pings.forget();
        }
        let announced = scans.and_then(|scans| *scans.announced.borrow());
        let signals = RemoteHostSignals {
            failure,
            tailnet: tailnet.tailnet,
            lan: probes.lan,
            announced: announced.map(|announced| announced.down),
            tailnet_ping: probes.tailnet_ping,
        };
        let cause = RemoteHostUnavailableCause::classify(signals);
        let announced = announced.filter(|announced| announced.down.cause() == cause);
        let effect = if announced.is_some() {
            AnnouncementEffect::Keeps { contact_started_at }
        } else {
            AnnouncementEffect::Ends { contact_started_at }
        };
        let listing = RemoteHostListing::Unreachable {
            reason,
            cause,
            last_known_sessions: self.sessions_last_known(host),
        };
        let gone_since = announced
            .map(|announced| announced.at)
            .or(signals.tailnet_gone_since());
        self.store_listing(host, listing, effect, gone_since);
    }

    /// Stores what contact with `host` showed as [`Self::store_listing_with`] does.
    fn store_listing(
        &self,
        host: &RemoteHost,
        listing: RemoteHostListing,
        effect: AnnouncementEffect,
        gone_since: Option<RemoteHostTime>,
    ) -> bool {
        let answered = matches!(listing, RemoteHostListing::Running(_));
        let unreachable = matches!(listing, RemoteHostListing::Unreachable { .. });
        self.store_listing_with(host, listing, effect, |connection, observed_at| {
            if answered {
                connection.observe_success(observed_at);
            } else if unreachable {
                connection.observe_failure(observed_at);
                // Another clock's time, which may run ahead of this server's.
                connection.observe_unavailable_since(gone_since.map(|gone| gone.min(observed_at)));
            }
        })
    }

    /// Stores `listing` for `host`, with `effect` on what the host announced, updating its contact
    /// history as `observe` does at the observation time; false when what the host announced has
    /// `effect` ignored, which leaves its listing as it is.
    fn store_listing_with(
        &self,
        host: &RemoteHost,
        listing: RemoteHostListing,
        effect: AnnouncementEffect,
        observe: impl FnOnce(&mut RemoteHostConnection, RemoteHostTime),
    ) -> bool {
        let observed_at = observation_time();
        let answered = matches!(listing, RemoteHostListing::Running(_));
        let mut transition = None;
        let mut stored = false;
        let scans = self.scans.get(host);
        self.listings.send_if_modified(|listings| {
            let Some(state) = listings.iter_mut().find(|state| &state.host == host) else {
                return false;
            };
            // Under the listings' lock, so an announcement never comes between this and the
            // listing it decides.
            stored = scans.is_none_or(|scans| scans.take_effect(effect));
            if !stored {
                return false;
            }
            let connection_previous = state.connection;
            observe(&mut state.connection, observed_at);
            // A refreshed `last_answered` is kept for the next publication without starting one.
            let changed = state.listing != listing
                || state.connection.differs_visibly_from(connection_previous);
            transition = ListingTransition::between(
                &state.listing,
                &listing,
                connection_previous,
                state.connection,
                observed_at,
            );
            state.listing = listing;
            changed
        });
        if let Some(transition) = transition {
            transition.log(host);
        }
        if stored
            && answered
            && let Some(scans) = scans
        {
            scans.tailnet_pings.forget();
        }
        stored
    }
}

/// A host going away or coming back, which the server log records once per change.
#[derive(Debug, Eq, PartialEq)]
enum ListingTransition {
    /// The host stopped answering, having answered since the server started or not.
    StoppedAnswering {
        answered_before: bool,
        cause: RemoteHostUnavailableCause,
        since: Option<RemoteHostTime>,
        reason: String,
    },
    AnswersAgain {
        unavailable_for: Option<Duration>,
    },
}

impl ListingTransition {
    /// The change from `previous` to `listing`, observed at `observed_at` as the connection
    /// turned from `connection_previous` to `connection`, if the host went away or came back; a
    /// new cause or reason while it stays away is none.
    fn between(
        previous: &RemoteHostListing,
        listing: &RemoteHostListing,
        connection_previous: RemoteHostConnection,
        connection: RemoteHostConnection,
        observed_at: RemoteHostTime,
    ) -> Option<Self> {
        match listing {
            RemoteHostListing::Unreachable { reason, cause, .. }
                if !matches!(previous, RemoteHostListing::Unreachable { .. }) =>
            {
                Some(Self::StoppedAnswering {
                    answered_before: matches!(previous, RemoteHostListing::Running(_)),
                    cause: *cause,
                    since: connection.unavailable_since(),
                    reason: reason.clone(),
                })
            }
            _ if listing.answers_again_after(previous) => {
                let since = connection_previous
                    .unavailable_since()
                    .or(connection_previous.disconnected_since());
                Some(Self::AnswersAgain {
                    unavailable_for: since.map(|since| {
                        Duration::from_millis(
                            u64::try_from(observed_at.unix_millis() - since.unix_millis())
                                .unwrap_or_default(),
                        )
                    }),
                })
            }
            _ => None,
        }
    }

    fn log(self, host: &RemoteHost) {
        match self {
            Self::StoppedAnswering {
                answered_before,
                cause,
                since,
                reason,
            } => {
                let since = since
                    .and_then(|since| jiff::Timestamp::from_millisecond(since.unix_millis()).ok())
                    .map(|since| since.to_string());
                let since = since.as_deref();
                if answered_before {
                    tracing::info!(%host, ?cause, since, %reason, "remote host stopped answering");
                } else {
                    tracing::info!(%host, ?cause, since, %reason, "remote host is not answering");
                }
            }
            Self::AnswersAgain { unavailable_for } => tracing::info!(
                %host,
                unavailable_s = unavailable_for.map(|unavailable| unavailable.as_secs()),
                "remote host answers again"
            ),
        }
    }
}

/// The local address to probe a host's machine at, as Tailscale gave it, unless `wake` shows this
/// box is on another network than the host's home network, where that address may be another
/// machine's; without a home network to tell, the address is probed.
fn lan_probe_address(tailnet: HostTailnet, wake: RemoteHostWake) -> Option<std::net::Ipv4Addr> {
    if wake.is_away_from_home_network() {
        return None;
    }
    tailnet.lan_address()
}

/// Whether a failure leaves the question a local network probe answers: whether the machine is up.
fn probes_lan(failure: Option<RemoteHostFailureKind>, tailnet: HostTailnet) -> bool {
    tailnet.tailnet.peer_offline() || failure.is_some_and(RemoteHostFailureKind::silent)
}

/// Whether a failure leaves the question a Tailscale ping answers: whether a machine Tailscale
/// lists online still answers on the tailnet. A failure in which something answered needs none,
/// and Tailscale's word that the machine is gone needs none either.
fn pings_tailnet(failure: RemoteHostFailureKind, tailnet: HostTailnet) -> bool {
    tailnet.tailnet.peer_online() && failure.silent()
}

/// What the probes after a silent failure found.
#[derive(Clone, Copy, Debug, Default)]
struct SilenceProbes {
    lan: Option<RemoteHostLanProbe>,
    tailnet_ping: Option<RemoteHostTailnetPing>,
}

/// What says a host's machine is gone without trying it.
#[derive(Clone, Copy, Debug)]
struct HostGone {
    tailnet: HostTailnet,
    /// The latest ping of the machine while Tailscale lists it online, however old.
    tailnet_ping: Option<RemoteHostTailnetPing>,
    /// Whether the host announced it went to sleep or shut down, and has not answered since.
    announced: bool,
}

impl HostGone {
    /// What says the host's machine is gone, with `tailnet` the latest Tailscale poll.
    fn observed(scans: &HostScans, tailnet: HostTailnet) -> Self {
        Self {
            tailnet,
            tailnet_ping: tailnet
                .ping_address
                .and_then(|address| scans.tailnet_pings.latest(address)),
            announced: scans.announced.borrow().is_some(),
        }
    }
}

/// Whether the watcher may hold a host as gone on its announcement or on Tailscale's word instead
/// of trying `ssh`: while either says its machine is gone, by its offline flag or by pings that
/// got no reply while it lists the machine online, the host did not answer its last contact,
/// whether the watcher's or another request's, and nobody asked to try it nor did it
/// show a sign of life, for at most `skip_duration_max` since it began skipping, so a stale report
/// or a lost wake announcement neither overrules the host's own answer nor holds it longer than a
/// failing host waits between attempts.
fn skips_ssh(
    gone: HostGone,
    attempted: bool,
    answered_last_contact: bool,
    skipped_for: Option<Duration>,
    skip_duration_max: Duration,
) -> bool {
    (gone.tailnet.tailnet.peer_gone(gone.tailnet_ping) || gone.announced)
        && !attempted
        && !answered_last_contact
        && skipped_for.is_none_or(|skipped_for| skipped_for < skip_duration_max)
}

/// Holds the sign of life `host` showed last until its spacing lets it bring an attempt, or opens
/// the spacing for a sign acted on at once.
fn hold_sign_of_life(
    host: &RemoteHost,
    signs_of_life: &mut watch::Receiver<Option<RemoteHostSignOfLife>>,
    spacing: &mut SignOfLifeSpacing,
) {
    let sign = *signs_of_life.borrow_and_update();
    tracing::debug!(%host, ?sign, "remote host showed a sign of life");
    if sign.is_some_and(RemoteHostSignOfLife::acts_at_once) {
        spacing.hold_at_once();
    } else {
        spacing.hold();
    }
}

/// Ends `host`'s sleep record as `change` announces, returning whether clients see it.
fn observe_woke(
    listings: &mut [RemoteHostSessions],
    host: &RemoteHost,
    change: RemoteHostPowerChange,
) -> bool {
    let Some(state) = listings.iter_mut().find(|state| &state.host == host) else {
        return false;
    };
    let previous = state.connection;
    state.connection.observe_power_change(change);
    state.connection.differs_visibly_from(previous)
}

/// The diagnostic a host's announcement leaves as its reason.
fn announced_reason(host: &RemoteHost, down: RemoteHostPowerDown) -> String {
    match down {
        RemoteHostPowerDown::Sleep(_) => format!("{host} announced it is going to sleep"),
        RemoteHostPowerDown::Shutdown(_) => format!("{host} announced it is shutting down"),
    }
}

/// How long the watcher waits after an attempt: the failure backoff while someone follows the
/// host, and at least `unfollowed_interval` while nobody does.
fn listing_wait(backoff: Duration, followed: bool, unfollowed_interval: Duration) -> Duration {
    if followed {
        backoff
    } else {
        backoff.max(unfollowed_interval)
    }
}

/// How soon a host that did not answer is tried again after this box resumed from sleep.
#[derive(Clone, Copy, Debug)]
struct ResumedRetries {
    /// How long after the resume an attempt that failed is retried soon.
    window: Duration,
    /// The longest wait after such a failure.
    spacing: Duration,
}

impl ResumedRetries {
    /// The longest wait after an attempt that started at `attempted`: the spacing for one that
    /// found the host not answering within the window after this box resumed at `resumed_at`, and
    /// no bound otherwise. An attempt already under way as this box resumed counts, since it failed
    /// once the box was back. One resume so brings at most the window over the spacing of such
    /// attempts at a host.
    fn wait_max(self, running: bool, resumed_at: Option<Instant>, attempted: Instant) -> Duration {
        let soon_after_resume = resumed_at.is_some_and(|resumed_at| {
            attempted.saturating_duration_since(resumed_at) < self.window
        });
        if !running && soon_after_resume {
            self.spacing
        } else {
            Duration::MAX
        }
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

/// The configured hosts, what waking each takes, and the page that wakes them while none answers.
pub(crate) struct ConfiguredRemoteHosts {
    pub(crate) hosts: mimux_infra::remote_hosts::RemoteHostsConfig,
    pub(crate) wake_targets: RemoteHostWakeTargets,
    pub(crate) wake_relay: Option<WakeRelayAddress>,
}

/// Reads `remote.wake_relay` from the user's configuration, as [`configured_hosts`] reads the
/// hosts; an unreadable `remote.wake_relay` names no relay and keeps the hosts.
fn configured_wake_relay(path: &Path) -> Option<WakeRelayAddress> {
    mimux_infra::remote_hosts::read_wake_relay(path).unwrap_or_else(|error| {
        tracing::error!(
            error = format!("{:#}", anyhow::Error::new(error)),
            "ignoring the configured wake relay"
        );
        None
    })
}

/// Reads `remote.wake` for `hosts` from the user's configuration, as [`configured_hosts`] reads
/// the hosts; an unreadable `remote.wake` names no targets and keeps the hosts.
fn configured_wake_targets(hermetic: bool, hosts: &[RemoteHost]) -> RemoteHostWakeTargets {
    let override_path = std::env::var_os("MIMUX_CONFIG").filter(|path| !path.is_empty());
    if hermetic && override_path.is_none() {
        return RemoteHostWakeTargets::default();
    }
    mimux_infra::remote_hosts::config_path(override_path)
        .and_then(|path| mimux_infra::remote_hosts::read_wake_targets(Path::new(&path), hosts))
        .unwrap_or_else(|error| {
            tracing::error!(
                error = format!("{:#}", anyhow::Error::new(error)),
                "ignoring the configured wake targets"
            );
            RemoteHostWakeTargets::default()
        })
}

/// Reads `remote.hosts`, `remote.upstream`, `remote.wake`, and `remote.wake_relay` from the user's
/// configuration,
/// warning when the hosts list `local_machine`, whose sessions there read as this machine's. A
/// hermetic server reads only an explicit `MIMUX_CONFIG`, and an unreadable configuration names no
/// hosts.
pub(crate) fn configured_hosts(
    hermetic: bool,
    local_machine: &MachineName,
) -> ConfiguredRemoteHosts {
    let override_path = std::env::var_os("MIMUX_CONFIG").filter(|path| !path.is_empty());
    if hermetic && override_path.is_none() {
        return ConfiguredRemoteHosts {
            hosts: mimux_infra::remote_hosts::RemoteHostsConfig::default(),
            wake_targets: RemoteHostWakeTargets::default(),
            wake_relay: None,
        };
    }
    let path = mimux_infra::remote_hosts::config_path(override_path);
    let wake_relay = path
        .as_ref()
        .ok()
        .and_then(|path| configured_wake_relay(path));
    let hosts = path.and_then(|path| mimux_infra::remote_hosts::read(Path::new(&path)));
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
    let wake_targets = configured_wake_targets(hermetic, &hosts.hosts);
    ConfiguredRemoteHosts {
        hosts,
        wake_targets,
        wake_relay,
    }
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

    #[tokio::test]
    async fn contact_with_a_host_that_announced_its_sleep_counts_once_this_box_resumed() {
        let notebook = RemoteHost::try_new("notebook".to_owned()).unwrap();
        let hosts = RemoteHosts::new(vec![notebook.clone()], SshRemoteHosts::default());
        let answer = || RemoteHostSessions {
            host: notebook.clone(),
            listing: RemoteHostListing::Running(Vec::new()),
            connection: RemoteHostConnection::default(),
            wake: RemoteHostWake::default(),
            wakeable_hosts: Vec::new(),
        };
        let refused = anyhow::anyhow!("Connection refused");
        let refusal_cause = async || {
            hosts
                .record_unreachable(
                    &notebook,
                    Instant::now(),
                    RemoteHostFailureKind::ConnectionRefused,
                    &refused,
                )
                .await
                .unwrap()
                .cause()
        };
        let sleep = RemoteHostPowerDown::Sleep(mimux_models::RemoteHostSleepReason::LidClosed);
        let announce_sleep =
            || hosts.record_power_change(&notebook, RemoteHostPowerChangeKind::Down(sleep));

        announce_sleep();
        hosts.record_observation(answer(), Instant::now());
        assert!(
            hosts.holds_unavailable(&notebook),
            "a session that opened as the host went down lists it as answering"
        );
        assert_eq!(refusal_cause().await, sleep.cause());

        hosts.observe_resumed();
        assert_eq!(
            refusal_cause().await,
            RemoteHostUnavailableCause::NotAnswering,
            "a refusal after this box resumed shows the host woke"
        );

        announce_sleep();
        hosts.observe_resumed();
        hosts.record_observation(answer(), Instant::now());
        assert!(!hosts.holds_unavailable(&notebook));

        announce_sleep();
        hosts.record_power_change(&notebook, RemoteHostPowerChangeKind::Woke);
        hosts.record_observation(answer(), Instant::now());
        assert!(
            !hosts.holds_unavailable(&notebook),
            "a host that announced it woke counts as answering at once"
        );
    }

    #[tokio::test]
    async fn contact_started_before_a_host_is_heard_again_says_nothing_however_late_it_ends() {
        let notebook = RemoteHost::try_new("notebook".to_owned()).unwrap();
        let hosts = RemoteHosts::new(vec![notebook.clone()], SshRemoteHosts::default())
            .with_timer_divisor(RemoteHostTimerDivisor::new(NonZeroU32::MAX));
        let observe_answer = |contact_started_at| {
            hosts.record_observation(
                RemoteHostSessions {
                    host: notebook.clone(),
                    listing: RemoteHostListing::Running(Vec::new()),
                    connection: RemoteHostConnection::default(),
                    wake: RemoteHostWake::default(),
                    wakeable_hosts: Vec::new(),
                },
                contact_started_at,
            );
        };
        let silent = anyhow::anyhow!("its Mimux sent no answer");
        let cause_after_silent_mimux = async |contact_started_at| {
            hosts
                .record_unreachable(
                    &notebook,
                    contact_started_at,
                    RemoteHostFailureKind::MimuxSilent,
                    &silent,
                )
                .await
                .unwrap()
                .cause()
        };
        let sleep = RemoteHostPowerDown::Sleep(mimux_models::RemoteHostSleepReason::LidClosed);

        let started_before_announcement = Instant::now();
        hosts.record_power_change(&notebook, RemoteHostPowerChangeKind::Down(sleep));
        hosts.scans[&notebook].wait_until_contact_is_heard().await;
        // This box's own resume hears no contact that started before the announcement either.
        hosts.observe_resumed();
        assert_eq!(
            cause_after_silent_mimux(started_before_announcement).await,
            sleep.cause(),
            "a relay admitted before the announcement names a silent Mimux"
        );
        observe_answer(started_before_announcement);
        assert!(
            hosts.holds_unavailable(&notebook),
            "a session opened before the announcement lists the host as answering"
        );

        assert_eq!(
            cause_after_silent_mimux(Instant::now()).await,
            RemoteHostUnavailableCause::MimuxNotAnswering
        );
        observe_answer(Instant::now());
        assert!(!hosts.holds_unavailable(&notebook));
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

    #[test]
    fn a_host_nobody_follows_is_listed_every_minute_or_at_its_failure_backoff() {
        let mut delays = RetryDelay::new(LISTING_INTERVAL, LISTING_DELAY_MAX);
        let waits: Vec<_> = [true, false, false, false, false, false, true]
            .into_iter()
            .map(|running| {
                listing_wait(delays.after(running), false, UNFOLLOWED_LISTING_INTERVAL).as_secs()
            })
            .collect();
        assert_eq!(waits, [60, 60, 60, 60, 120, 120, 60]);
        assert_eq!(
            listing_wait(LISTING_INTERVAL, true, UNFOLLOWED_LISTING_INTERVAL),
            LISTING_INTERVAL
        );
    }

    #[test]
    fn a_home_address_is_probed_unless_this_box_is_on_another_network_than_the_hosts_home() {
        use mimux_models::RemoteHostWakeRefusal::{NetworkUnknown, OtherNetwork, Unconfigured};
        let home = std::net::Ipv4Addr::new(192, 168, 1, 20);
        let offline = HostTailnet {
            tailnet: mimux_models::RemoteHostTailnet::Peer(
                mimux_models::RemoteHostTailnetPeer::Offline { last_seen: None },
            ),
            home_address: Some(home),
            ping_address: None,
        };
        for wake in [
            RemoteHostWake::Ready,
            RemoteHostWake::Refused(Unconfigured),
            RemoteHostWake::Refused(NetworkUnknown),
        ] {
            assert_eq!(lan_probe_address(offline, wake), Some(home), "{wake:?}");
        }
        assert_eq!(
            lan_probe_address(offline, RemoteHostWake::Refused(OtherNetwork)),
            None,
            "another network's machine may answer at the host's home address"
        );
        assert_eq!(
            lan_probe_address(
                HostTailnet {
                    tailnet: mimux_models::RemoteHostTailnet::Unknown,
                    ..offline
                },
                RemoteHostWake::Ready
            ),
            None
        );
    }

    #[test]
    fn a_host_that_fails_soon_after_this_box_resumes_is_tried_again_within_the_spacing() {
        let retries = ResumedRetries {
            window: RESUMED_RETRY_WINDOW,
            spacing: REQUESTED_LISTING_SPACING_MIN,
        };
        let resumed = Instant::now();
        let seconds = Duration::from_secs;
        assert_eq!(
            retries.wait_max(false, Some(resumed), resumed + seconds(5)),
            REQUESTED_LISTING_SPACING_MIN
        );
        assert_eq!(
            retries.wait_max(
                false,
                Some(resumed),
                resumed.checked_sub(seconds(1)).unwrap()
            ),
            REQUESTED_LISTING_SPACING_MIN,
            "an attempt under way as the box resumed failed once it was back"
        );
        assert_eq!(
            retries.wait_max(false, Some(resumed), resumed + RESUMED_RETRY_WINDOW),
            Duration::MAX,
            "past the window the backoff holds again"
        );
        assert_eq!(
            retries.wait_max(true, Some(resumed), resumed),
            Duration::MAX,
            "a host that answered keeps its interval"
        );
        assert_eq!(retries.wait_max(false, None, resumed), Duration::MAX);
    }

    #[test]
    fn ssh_is_skipped_only_while_tailscale_holds_the_machine_gone_up_to_the_backoff_ceiling() {
        let offline = HostTailnet {
            tailnet: mimux_models::RemoteHostTailnet::Peer(
                mimux_models::RemoteHostTailnetPeer::Offline { last_seen: None },
            ),
            home_address: None,
            ping_address: None,
        };
        let online = HostTailnet {
            tailnet: mimux_models::RemoteHostTailnet::Peer(
                mimux_models::RemoteHostTailnetPeer::Online {
                    last_handshake: None,
                },
            ),
            home_address: None,
            ping_address: Some(std::net::IpAddr::from([100, 64, 0, 9])),
        };
        let minute = Duration::from_mins(1);
        let gone = |tailnet| HostGone {
            tailnet,
            tailnet_ping: None,
            announced: false,
        };
        assert!(skips_ssh(
            gone(offline),
            false,
            false,
            None,
            LISTING_DELAY_MAX
        ));
        assert!(skips_ssh(
            gone(offline),
            false,
            false,
            Some(minute),
            LISTING_DELAY_MAX
        ));
        assert!(
            !skips_ssh(
                gone(offline),
                false,
                false,
                Some(LISTING_DELAY_MAX),
                LISTING_DELAY_MAX
            ),
            "a stale report holds the host no longer than the backoff ceiling"
        );
        assert!(!skips_ssh(
            gone(offline),
            true,
            false,
            None,
            LISTING_DELAY_MAX
        ));
        assert!(
            !skips_ssh(gone(offline), false, true, None, LISTING_DELAY_MAX),
            "a host that answered its last contact is tried, whatever Tailscale says"
        );
        let announced = HostGone {
            tailnet: online,
            tailnet_ping: None,
            announced: true,
        };
        assert!(
            skips_ssh(announced, false, false, Some(minute), LISTING_DELAY_MAX),
            "a host that announced it went to sleep is not tried while Tailscale lags"
        );
        assert!(!skips_ssh(
            announced,
            false,
            false,
            Some(LISTING_DELAY_MAX),
            LISTING_DELAY_MAX
        ));
        assert!(
            !skips_ssh(announced, true, false, None, LISTING_DELAY_MAX),
            "a retry, a tab, a session, or a sign of life ends the hold"
        );
        assert!(!skips_ssh(
            gone(online),
            false,
            false,
            None,
            LISTING_DELAY_MAX
        ));
        assert!(!skips_ssh(
            gone(HostTailnet::default()),
            false,
            false,
            None,
            LISTING_DELAY_MAX
        ));
    }

    #[test]
    fn a_ping_that_got_no_reply_skips_ssh_as_the_offline_flag_does_up_to_the_same_ceiling() {
        let online = HostTailnet {
            tailnet: mimux_models::RemoteHostTailnet::Peer(
                mimux_models::RemoteHostTailnetPeer::Online {
                    last_handshake: None,
                },
            ),
            home_address: None,
            ping_address: Some(std::net::IpAddr::from([100, 64, 0, 9])),
        };
        let pinged = |tailnet_ping| HostGone {
            tailnet: online,
            tailnet_ping: Some(tailnet_ping),
            announced: false,
        };
        let silent = pinged(RemoteHostTailnetPing::NoReply);
        assert!(skips_ssh(silent, false, false, None, LISTING_DELAY_MAX));
        assert!(skips_ssh(
            silent,
            false,
            false,
            Some(Duration::from_mins(1)),
            LISTING_DELAY_MAX
        ));
        assert!(!skips_ssh(
            silent,
            false,
            false,
            Some(LISTING_DELAY_MAX),
            LISTING_DELAY_MAX
        ));
        assert!(
            !skips_ssh(silent, true, false, None, LISTING_DELAY_MAX),
            "a retry, a tab, a session, or a sign of life ends the hold"
        );
        assert!(!skips_ssh(silent, false, true, None, LISTING_DELAY_MAX));
        assert!(
            !skips_ssh(
                pinged(RemoteHostTailnetPing::Answered),
                false,
                false,
                None,
                LISTING_DELAY_MAX
            ),
            "a machine that answers on the tailnet is tried"
        );
        assert!(
            !skips_ssh(
                pinged(RemoteHostTailnetPing::NoReplyUnconfirmed),
                false,
                false,
                None,
                LISTING_DELAY_MAX
            ),
            "a ping without a reply that may be this box's own silence holds nothing"
        );
    }

    #[test]
    fn only_a_silent_failure_at_a_machine_tailscale_lists_online_is_pinged() {
        use RemoteHostFailureKind::{
            AuthenticationFailed, ConnectTimedOut, ConnectionLost, ConnectionRefused,
            DurationExceeded, MimuxServerStopped, NoRoute, ResolveFailed,
        };
        let tailnet = |state| HostTailnet {
            tailnet: mimux_models::RemoteHostTailnet::Peer(state),
            home_address: None,
            ping_address: None,
        };
        let online = tailnet(mimux_models::RemoteHostTailnetPeer::Online {
            last_handshake: None,
        });
        for failure in [ConnectTimedOut, NoRoute, ConnectionLost, DurationExceeded] {
            assert!(pings_tailnet(failure, online), "{failure:?}");
        }
        for failure in [
            ConnectionRefused,
            AuthenticationFailed,
            MimuxServerStopped,
            ResolveFailed,
        ] {
            assert!(!pings_tailnet(failure, online), "{failure:?}");
        }
        let offline = tailnet(mimux_models::RemoteHostTailnetPeer::Offline { last_seen: None });
        assert!(!pings_tailnet(ConnectTimedOut, offline));
        assert!(!pings_tailnet(ConnectTimedOut, HostTailnet::default()));
    }
}
