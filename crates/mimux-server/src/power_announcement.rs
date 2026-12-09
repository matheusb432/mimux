//! Tells the other boxes and the clients this server serves when this machine goes to sleep,
//! shuts down, or wakes, as logind reports it.
//!
//! The network goes down in the same moment the machine decides to sleep, so what goes out has to
//! leave first and is best effort: the `power` presence list starts on the streams the peers
//! already hold open, then each client gets a notice and its connection closes, both from memory,
//! and the machine is let go once every peer acknowledged the list or its stream ended and every
//! client was closed, or after a bound well inside logind's delay limit, whatever failed. A peer
//! whose older build acknowledges nothing counts once the list left this server whole. Peers that
//! miss the announcement infer the outage as before.

use std::{collections::BTreeSet, future::Future, sync::Arc, time::Duration};

use mimux_application::ports::{PowerEvent, PowerEventSource, PowerEvents};
use mimux_models::{MachineName, RemoteHostPowerChangeKind, RemoteHostPowerDown};
use mimux_replica_models::PresenceList;
use mimux_wire::host_power::{HostPowerAnnouncement, StreamConnectionNotice, power_presence};
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use crate::{
    retry_delay::RetryDelay,
    state::AppState,
    webtransport::{ClientNotices, TransportRuntime},
    workspace_replication::{PeersTold, PresenceParting},
};

/// Bounds the work logind waits for before the machine goes down, from logind's signal on, which
/// includes learning why the machine goes down.
const GOING_DOWN_DURATION_MAX: Duration = Duration::from_millis(1_500);
/// What the log says once this machine is let go.
const GOES_DOWN_ALL_TOLD: &str =
    "this machine goes down; the other boxes and its clients were told";
const GOES_DOWN_CLIENTS_TOLD: &str =
    "this machine goes down; its clients were told, and no other box shares its workspace";
const GOES_DOWN_SOME_UNTOLD: &str =
    "this machine goes down; not every other box and client is known to have been told";
/// How long this server runs on after logind announced a sleep before it takes the sleep as
/// stuck, as when a driver hangs the suspend, and the box back up. Tokio's clock follows
/// `CLOCK_MONOTONIC`, which stops while the machine is suspended, so a real sleep never counts.
const SLEEP_AWAKE_DURATION_MAX: Duration = Duration::from_mins(2);
/// Retries reaching logind after it was lost or could not be reached.
const REOPEN_DELAY_MIN: Duration = Duration::from_secs(1);
const REOPEN_DELAY_MAX: Duration = Duration::from_mins(5);

/// What announcing a power change does, apart from deciding its order and bounds.
pub(crate) trait PowerAnnouncer: Send + Sync + 'static {
    /// Publishes `announcement` as this box's `power` presence list, the last one the streams to
    /// the peers send, or returns `None` when it could not.
    fn part(&self, announcement: HostPowerAnnouncement) -> Option<PresenceParting>;

    /// Tells every client this box goes down and closes its connection, counting each in the
    /// notices returned; the connections that stream to peers close by about `deadline`.
    fn close_clients(
        &self,
        notice: StreamConnectionNotice,
        deadline: Instant,
    ) -> Arc<ClientNotices>;

    /// The peers this box joined, or `None` before they were read.
    fn joined_peers(&self) -> Option<BTreeSet<MachineName>>;

    /// Resolves once no connection is open.
    fn clients_closed(&self) -> impl Future<Output = ()> + Send;

    /// Publishes `announcement` as this box's `power` presence list and takes the box back up:
    /// clients connect again and the waits on every peer start again.
    fn back_up(&self, announcement: HostPowerAnnouncement);
}

/// The longest the work before going down takes: [`GOING_DOWN_DURATION_MAX`], or half the time
/// logind waits when that is shorter.
fn going_down_duration_max(wait_max: Option<Duration>) -> Duration {
    wait_max.map_or(GOING_DOWN_DURATION_MAX, |wait_max| {
        GOING_DOWN_DURATION_MAX.min(wait_max / 2)
    })
}

/// What this box last told the other boxes about its power.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Announced {
    Up,
    Asleep { signaled_at: Instant },
    ShutDown,
}

impl Announced {
    fn sleep_stuck_at(self) -> Option<Instant> {
        match self {
            Self::Asleep { signaled_at } => Some(signaled_at + SLEEP_AWAKE_DURATION_MAX),
            Self::Up | Self::ShutDown => None,
        }
    }
}

/// Follows this machine's power changes until `cancellation`, announcing each, and connects to
/// logind again with a growing delay after it was lost or could not be reached. Reaching logind
/// again after announcing the machine down, without hearing it come back, announces it woke,
/// since this server runs again.
pub(crate) async fn follow_power<Source: PowerEventSource>(
    source: Source,
    announcer: impl PowerAnnouncer,
    cancellation: CancellationToken,
) {
    let mut delays = RetryDelay::new(REOPEN_DELAY_MIN, REOPEN_DELAY_MAX);
    let mut unreachable = false;
    let mut last_announced = Announced::Up;
    loop {
        let opened = tokio::select! {
            () = cancellation.cancelled() => return,
            opened = source.open() => opened,
        };
        match opened {
            Ok(events) => {
                delays.after(true);
                unreachable = false;
                tracing::debug!("following this machine's sleeps and shutdowns");
                if last_announced != Announced::Up {
                    last_announced = wake(&announcer);
                }
                let followed =
                    follow_events(events, &announcer, &mut last_announced, &cancellation);
                if followed.await == Followed::Stopped {
                    return;
                }
            }
            Err(error) => {
                if !unreachable {
                    tracing::info!(
                        error = format!("{:#}", anyhow::Error::from(error)),
                        "this machine's sleeps and shutdowns cannot be followed, so the other \
                         boxes infer them"
                    );
                }
                unreachable = true;
            }
        }
        tokio::select! {
            () = cancellation.cancelled() => return,
            () = tokio::time::sleep(delays.after(false)) => {}
        }
    }
}

/// How following one connection to logind ended.
#[derive(Debug, Eq, PartialEq)]
enum Followed {
    Lost,
    Stopped,
}

/// Announces each of `events` until the connection is lost or `cancellation`, keeping what it
/// announced last in `last_announced`.
async fn follow_events<Events: PowerEvents>(
    mut events: Events,
    announcer: &impl PowerAnnouncer,
    last_announced: &mut Announced,
    cancellation: &CancellationToken,
) -> Followed {
    loop {
        let sleep_stuck_at = last_announced.sleep_stuck_at();
        let event = tokio::select! {
            () = cancellation.cancelled() => return Followed::Stopped,
            () = sleep_until_some(sleep_stuck_at) => {
                tracing::warn!(
                    awake_for_s = SLEEP_AWAKE_DURATION_MAX.as_secs(),
                    "this machine's sleep appears stuck, since this server still runs well after \
                     logind announced it, so the box is announced back up and serves clients again"
                );
                *last_announced = wake(announcer);
                continue;
            }
            event = events.next_event() => event,
        };
        match event {
            Ok(event) => *last_announced = announce(event, announcer, cancellation).await,
            Err(error) => {
                tracing::warn!(
                    error = format!("{:#}", anyhow::Error::from(error)),
                    "lost this machine's sleeps and shutdowns"
                );
                return Followed::Lost;
            }
        }
    }
}

/// Announces `event`, returning what this box announced.
async fn announce<Hold>(
    event: PowerEvent<Hold>,
    announcer: &impl PowerAnnouncer,
    cancellation: &CancellationToken,
) -> Announced {
    match event {
        PowerEvent::GoingDown {
            down,
            hold,
            wait_max,
            signaled_at,
        } => {
            let deadline = signaled_at + going_down_duration_max(wait_max);
            go_down(down, hold, (signaled_at, deadline), announcer, cancellation).await;
            match down {
                RemoteHostPowerDown::Sleep(_) => Announced::Asleep { signaled_at },
                RemoteHostPowerDown::Shutdown(_) => Announced::ShutDown,
            }
        }
        PowerEvent::Woke => wake(announcer),
    }
}

async fn sleep_until_some(at: Option<Instant>) {
    match at {
        Some(at) => tokio::time::sleep_until(at).await,
        None => std::future::pending().await,
    }
}

/// Announces this machine woke and takes the box back up.
fn wake(announcer: &impl PowerAnnouncer) -> Announced {
    announcer.back_up(HostPowerAnnouncement {
        kind: RemoteHostPowerChangeKind::Woke,
        sent_at_unix_millis: crate::workspace_replication::now_replica_wall_time().unix_millis(),
    });
    tracing::info!("this machine is back up, which the other boxes hear as they follow it again");
    Announced::Up
}

/// Announces `down`, which logind signaled at `signaled_at`, until `deadline`, then drops
/// `hold`, which lets the machine go down; every early return, a panic, or `cancellation` drops
/// it too.
async fn go_down<Hold>(
    down: RemoteHostPowerDown,
    hold: Hold,
    (signaled_at, deadline): (Instant, Instant),
    announcer: &impl PowerAnnouncer,
    cancellation: &CancellationToken,
) {
    let sent_at_unix_millis = crate::workspace_replication::now_replica_wall_time().unix_millis();
    let mut parting = announcer.part(HostPowerAnnouncement {
        kind: RemoteHostPowerChangeKind::Down(down),
        sent_at_unix_millis,
    });
    let notices = announcer.close_clients(
        StreamConnectionNotice::GoingDown {
            down,
            sent_at_unix_millis,
        },
        deadline,
    );
    let finished = tokio::select! {
        () = cancellation.cancelled() => false,
        finished = tokio::time::timeout_at(deadline, async {
            let peers_settled = async {
                if let Some(parting) = &mut parting {
                    parting.settled().await;
                }
            };
            tokio::join!(peers_settled, announcer.clients_closed());
        }) => finished.is_ok(),
    };
    let joined = announcer.joined_peers();
    let peers = parting.as_ref().map_or_else(PeersTold::default, |parting| {
        parting.peers_told(joined.as_ref().unwrap_or(&BTreeSet::new()))
    });
    let all_known = finished && parting.is_some() && joined.is_some() && notices.missed() == 0;
    tracing::info!(
        ?down,
        elapsed_ms = u64::try_from(signaled_at.elapsed().as_millis()).unwrap_or(u64::MAX),
        finished,
        peers_told = peers.acknowledged,
        peers_unconfirmed = peers.unconfirmed,
        peers_silent = peers.silent,
        peers_gone = peers.gone,
        peers_absent = peers.absent,
        clients_told = notices.acknowledged(),
        clients_missed = notices.missed(),
        "{}",
        match all_known && peers.all() {
            true if peers.acknowledged > 0 => GOES_DOWN_ALL_TOLD,
            true => GOES_DOWN_CLIENTS_TOLD,
            false => GOES_DOWN_SOME_UNTOLD,
        }
    );
    drop(hold);
}

/// Announces through this server's replication presence and WebTransport listener.
pub(crate) struct ServerPowerAnnouncer {
    pub(crate) state: AppState,
    pub(crate) transport: Arc<TransportRuntime>,
}

impl PowerAnnouncer for ServerPowerAnnouncer {
    fn part(&self, announcement: HostPowerAnnouncement) -> Option<PresenceParting> {
        power_list(announcement).map(|list| self.state.workspace.presence().publish_parting(list))
    }

    fn close_clients(
        &self,
        notice: StreamConnectionNotice,
        deadline: Instant,
    ) -> Arc<ClientNotices> {
        self.transport.announce_going_down(notice, deadline)
    }

    fn joined_peers(&self) -> Option<BTreeSet<MachineName>> {
        self.state.workspace.joined()
    }

    async fn clients_closed(&self) {
        self.transport.connections_closed().await;
    }

    fn back_up(&self, announcement: HostPowerAnnouncement) {
        if let Some(list) = power_list(announcement) {
            self.state.workspace.presence().publish_return(list);
        }
        self.transport.announce_up();
        self.state.remote_hosts.observe_resumed();
        self.state.workspace.request_sync();
    }
}

fn power_list(announcement: HostPowerAnnouncement) -> Option<PresenceList> {
    power_presence(announcement)
        .inspect_err(|error| {
            tracing::warn!(
                error = format!("{error:#}"),
                "this machine's power announcement fits no presence list"
            );
        })
        .ok()
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use mimux_application::ports::PowerEventsError;
    use mimux_models::{RemoteHostShutdownKind, RemoteHostSleepReason};
    use tokio::sync::{mpsc, watch};

    use super::*;
    use crate::workspace_replication::{PresenceConfirmation, PresenceDelivery, ReplicaPresence};

    const IDLE: RemoteHostPowerDown = RemoteHostPowerDown::Sleep(RemoteHostSleepReason::Idle);

    #[derive(Clone, Debug, Eq, PartialEq)]
    enum Step {
        Published(RemoteHostPowerChangeKind),
        ClientsClosed(RemoteHostPowerDown),
        BackUp,
        Released,
    }

    /// Records each step; its one peer confirms the list, and clients close, once the test says so.
    #[derive(Clone)]
    struct FakeAnnouncer {
        steps: Arc<Mutex<Vec<(Step, Instant)>>>,
        presence: Arc<ReplicaPresence>,
        peer: Arc<Mutex<Option<PresenceDelivery>>>,
        clients_closed: watch::Sender<bool>,
    }

    impl FakeAnnouncer {
        fn new() -> Self {
            let presence = ReplicaPresence::default();
            let peer = presence.deliver(PresenceConfirmation::AcknowledgedBy(
                MachineName::try_new("gus".to_owned()).unwrap(),
            ));
            Self {
                steps: Arc::default(),
                presence: Arc::new(presence),
                peer: Arc::new(Mutex::new(Some(peer))),
                clients_closed: watch::Sender::new(false),
            }
        }

        fn peer_confirms(&self) {
            let revision = self.presence.local().borrow().revision;
            let mut peer = self.peer.lock().unwrap();
            let peer = peer.as_mut().unwrap();
            peer.hand(revision);
            peer.confirm(revision);
        }

        fn peer_leaves(&self) {
            *self.peer.lock().unwrap() = None;
        }

        fn record(&self, step: Step) {
            self.steps.lock().unwrap().push((step, Instant::now()));
        }

        fn steps(&self) -> Vec<Step> {
            self.steps
                .lock()
                .unwrap()
                .iter()
                .map(|(step, _)| step.clone())
                .collect()
        }

        fn released_after(&self, start: Instant) -> Option<Duration> {
            self.first_after(&Step::Released, start)
        }

        fn first_after(&self, wanted: &Step, start: Instant) -> Option<Duration> {
            self.steps
                .lock()
                .unwrap()
                .iter()
                .find(|(step, _)| step == wanted)
                .map(|(_, at)| at.duration_since(start))
        }
    }

    impl PowerAnnouncer for FakeAnnouncer {
        fn part(&self, announcement: HostPowerAnnouncement) -> Option<PresenceParting> {
            self.record(Step::Published(announcement.kind));
            power_list(announcement).map(|list| self.presence.publish_parting(list))
        }

        fn close_clients(
            &self,
            notice: StreamConnectionNotice,
            _deadline: Instant,
        ) -> Arc<ClientNotices> {
            let StreamConnectionNotice::GoingDown { down, .. } = notice;
            self.record(Step::ClientsClosed(down));
            Arc::default()
        }

        fn joined_peers(&self) -> Option<BTreeSet<MachineName>> {
            Some(BTreeSet::new())
        }

        async fn clients_closed(&self) {
            let _ = self
                .clients_closed
                .subscribe()
                .wait_for(|closed| *closed)
                .await;
        }

        fn back_up(&self, announcement: HostPowerAnnouncement) {
            self.record(Step::Published(announcement.kind));
            self.record(Step::BackUp);
        }
    }

    /// Records that the machine was let go once dropped.
    struct FakeHold(FakeAnnouncer);

    impl Drop for FakeHold {
        fn drop(&mut self) {
            self.0.record(Step::Released);
        }
    }

    /// Hands out the events the test sends; a closed sender loses the connection.
    struct FakeSource {
        connections: Mutex<mpsc::UnboundedReceiver<mpsc::UnboundedReceiver<FakeEvent>>>,
        opens: Arc<Mutex<Vec<Instant>>>,
    }

    type FakeEvent = PowerEvent<FakeHold>;

    struct FakeEvents(mpsc::UnboundedReceiver<FakeEvent>);

    impl PowerEvents for FakeEvents {
        type Hold = FakeHold;

        async fn next_event(&mut self) -> Result<FakeEvent, PowerEventsError> {
            self.0
                .recv()
                .await
                .ok_or_else(|| PowerEventsError(anyhow::anyhow!("logind left")))
        }
    }

    impl PowerEventSource for FakeSource {
        type Events = FakeEvents;

        fn open(&self) -> impl Future<Output = Result<FakeEvents, PowerEventsError>> + Send {
            self.opens.lock().unwrap().push(Instant::now());
            std::future::ready(match self.connections.lock().unwrap().try_recv() {
                Ok(events) => Ok(FakeEvents(events)),
                Err(_) => Err(PowerEventsError(anyhow::anyhow!("no logind"))),
            })
        }
    }

    struct Following {
        announcer: FakeAnnouncer,
        events: mpsc::UnboundedSender<FakeEvent>,
        connections: mpsc::UnboundedSender<mpsc::UnboundedReceiver<FakeEvent>>,
        opens: Arc<Mutex<Vec<Instant>>>,
        cancellation: CancellationToken,
        task: tokio::task::JoinHandle<()>,
    }

    impl Following {
        fn start() -> Self {
            let announcer = FakeAnnouncer::new();
            let (connections, receiver) = mpsc::unbounded_channel();
            let (events, events_receiver) = mpsc::unbounded_channel();
            connections.send(events_receiver).unwrap();
            let opens = Arc::default();
            let source = FakeSource {
                connections: Mutex::new(receiver),
                opens: Arc::clone(&opens),
            };
            let cancellation = CancellationToken::new();
            let task = tokio::spawn(follow_power(
                source,
                announcer.clone(),
                cancellation.clone(),
            ));
            Self {
                announcer,
                events,
                connections,
                opens,
                cancellation,
                task,
            }
        }

        fn go_down(&self, wait_max: Option<Duration>) -> Instant {
            self.go_down_signaled(wait_max, Instant::now())
        }

        /// Has logind say, now, that the machine goes down, as it signaled at `signaled_at`.
        fn go_down_signaled(&self, wait_max: Option<Duration>, signaled_at: Instant) -> Instant {
            self.go_down_as(IDLE, wait_max, signaled_at)
        }

        fn go_down_as(
            &self,
            down: RemoteHostPowerDown,
            wait_max: Option<Duration>,
            signaled_at: Instant,
        ) -> Instant {
            let sent = self.events.send(PowerEvent::GoingDown {
                down,
                hold: FakeHold(self.announcer.clone()),
                wait_max,
                signaled_at,
            });
            assert!(sent.is_ok(), "the follower stopped");
            Instant::now()
        }

        async fn settle(&self) {
            for _ in 0..20 {
                tokio::task::yield_now().await;
            }
        }
    }

    #[tokio::test(start_paused = true)]
    async fn going_down_starts_the_presence_then_closes_clients_and_lets_go_once_both_are_done() {
        let following = Following::start();
        let start = following.go_down(Some(Duration::from_secs(5)));
        following.settle().await;
        assert_eq!(
            following.announcer.steps(),
            [
                Step::Published(RemoteHostPowerChangeKind::Down(IDLE)),
                Step::ClientsClosed(IDLE),
            ],
            "the machine is held until the peers have the list and the clients are closed"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
        following.announcer.peer_confirms();
        following.settle().await;
        assert!(following.announcer.released_after(start).is_none());
        following.announcer.clients_closed.send_replace(true);
        following.settle().await;
        assert_eq!(
            following.announcer.released_after(start),
            Some(Duration::from_millis(100))
        );
        following.cancellation.cancel();
        following.task.await.unwrap();
    }

    #[tokio::test(start_paused = true)]
    async fn a_peer_that_never_takes_the_list_holds_the_machine_only_until_the_bound() {
        let following = Following::start();
        following.announcer.clients_closed.send_replace(true);
        let start = following.go_down(Some(Duration::from_secs(5)));
        tokio::time::sleep(Duration::from_secs(10)).await;
        assert_eq!(
            following.announcer.released_after(start),
            Some(GOING_DOWN_DURATION_MAX)
        );

        let start = following.go_down(Some(Duration::from_secs(2)));
        tokio::time::sleep(Duration::from_secs(10)).await;
        let released = following
            .announcer
            .steps
            .lock()
            .unwrap()
            .iter()
            .filter(|(step, _)| *step == Step::Released)
            .nth(1)
            .map(|(_, at)| at.duration_since(start));
        assert_eq!(
            released,
            Some(Duration::from_secs(1)),
            "half of a shorter logind delay limit"
        );
        following.cancellation.cancel();
        following.task.await.unwrap();
    }

    #[tokio::test(start_paused = true)]
    async fn the_bound_counts_from_loginds_signal_including_learning_why() {
        let following = Following::start();
        following.announcer.clients_closed.send_replace(true);
        let signaled_at = Instant::now();
        tokio::time::sleep(Duration::from_millis(250)).await;
        following.go_down_signaled(Some(Duration::from_secs(5)), signaled_at);
        tokio::time::sleep(Duration::from_secs(10)).await;
        assert_eq!(
            following.announcer.released_after(signaled_at),
            Some(GOING_DOWN_DURATION_MAX)
        );
        following.cancellation.cancel();
        following.task.await.unwrap();
    }

    #[tokio::test(start_paused = true)]
    async fn losing_logind_while_down_announces_the_wake_once_logind_is_reached_again() {
        let following = Following::start();
        following.announcer.peer_leaves();
        following.announcer.clients_closed.send_replace(true);
        following.go_down(None);
        following.settle().await;
        let Following {
            announcer,
            events,
            connections,
            cancellation,
            task,
            ..
        } = following;
        drop(events);
        let (_events, receiver) = mpsc::unbounded_channel();
        connections.send(receiver).unwrap();
        tokio::time::sleep(Duration::from_secs(5)).await;
        assert_eq!(
            announcer.steps(),
            [
                Step::Published(RemoteHostPowerChangeKind::Down(IDLE)),
                Step::ClientsClosed(IDLE),
                Step::Released,
                Step::Published(RemoteHostPowerChangeKind::Woke),
                Step::BackUp,
            ]
        );
        cancellation.cancel();
        task.await.unwrap();
    }

    #[tokio::test(start_paused = true)]
    async fn stopping_the_server_while_it_announces_lets_the_machine_go_at_once() {
        let following = Following::start();
        let start = following.go_down(None);
        tokio::time::sleep(Duration::from_millis(200)).await;
        following.cancellation.cancel();
        following.task.await.unwrap();
        assert_eq!(
            following.announcer.released_after(start),
            Some(Duration::from_millis(200))
        );
    }

    #[tokio::test(start_paused = true)]
    async fn waking_announces_it_and_takes_the_box_back_up() {
        let following = Following::start();
        assert!(following.events.send(PowerEvent::Woke).is_ok(), "stopped");
        following.settle().await;
        assert_eq!(
            following.announcer.steps(),
            [
                Step::Published(RemoteHostPowerChangeKind::Woke),
                Step::BackUp
            ]
        );
        following.cancellation.cancel();
        following.task.await.unwrap();
    }

    #[tokio::test(start_paused = true)]
    async fn a_sleep_that_has_not_happened_by_its_limit_takes_the_box_back_up() {
        let following = Following::start();
        following.announcer.peer_leaves();
        following.announcer.clients_closed.send_replace(true);
        let start = following.go_down(None);
        tokio::time::sleep(SLEEP_AWAKE_DURATION_MAX.saturating_sub(Duration::from_secs(1))).await;
        assert_eq!(
            following.announcer.steps(),
            [
                Step::Published(RemoteHostPowerChangeKind::Down(IDLE)),
                Step::ClientsClosed(IDLE),
                Step::Released,
            ],
            "a sleep may take a while to begin"
        );
        tokio::time::sleep(Duration::from_secs(2)).await;
        assert_eq!(
            following.announcer.first_after(&Step::BackUp, start),
            Some(SLEEP_AWAKE_DURATION_MAX)
        );
        assert_eq!(
            following.announcer.steps()[3..],
            [
                Step::Published(RemoteHostPowerChangeKind::Woke),
                Step::BackUp
            ]
        );
        following.cancellation.cancel();
        following.task.await.unwrap();
    }

    #[tokio::test(start_paused = true)]
    async fn a_wake_within_the_sleeps_limit_takes_the_box_back_up_once() {
        let following = Following::start();
        following.announcer.peer_leaves();
        following.announcer.clients_closed.send_replace(true);
        following.go_down(None);
        tokio::time::sleep(Duration::from_secs(10)).await;
        assert!(following.events.send(PowerEvent::Woke).is_ok(), "stopped");
        tokio::time::sleep(SLEEP_AWAKE_DURATION_MAX * 10).await;
        let backed_up = following
            .announcer
            .steps()
            .iter()
            .filter(|step| **step == Step::BackUp)
            .count();
        assert_eq!(backed_up, 1);
        following.cancellation.cancel();
        following.task.await.unwrap();
    }

    #[tokio::test(start_paused = true)]
    async fn a_shutdown_that_has_not_happened_keeps_the_box_down() {
        let following = Following::start();
        following.announcer.peer_leaves();
        following.announcer.clients_closed.send_replace(true);
        let power_off = RemoteHostPowerDown::Shutdown(RemoteHostShutdownKind::PowerOff);
        following.go_down_as(power_off, None, Instant::now());
        tokio::time::sleep(SLEEP_AWAKE_DURATION_MAX * 10).await;
        assert_eq!(
            following.announcer.steps(),
            [
                Step::Published(RemoteHostPowerChangeKind::Down(power_off)),
                Step::ClientsClosed(power_off),
                Step::Released,
            ]
        );
        following.cancellation.cancel();
        following.task.await.unwrap();
    }

    #[tokio::test(start_paused = true)]
    async fn a_lost_or_missing_logind_is_reached_again_less_often() {
        let following = Following::start();
        following.settle().await;
        let Following {
            announcer,
            events,
            opens,
            connections,
            cancellation,
            task,
        } = following;
        drop(events);
        tokio::time::sleep(Duration::from_secs(20)).await;
        let started = opens.lock().unwrap()[0];
        let waits: Vec<_> = opens
            .lock()
            .unwrap()
            .iter()
            .map(|at| at.duration_since(started).as_secs())
            .collect();
        assert_eq!(waits, [0, 1, 3, 7, 15], "reopened after 1, 2, 4, 8 s");
        assert!(
            announcer.steps().is_empty(),
            "a box that announced nothing announces no wake"
        );
        let (_events, receiver) = mpsc::unbounded_channel();
        connections.send(receiver).unwrap();
        tokio::time::sleep(Duration::from_secs(60)).await;
        assert_eq!(
            opens.lock().unwrap().len(),
            6,
            "a reached logind is followed"
        );
        cancellation.cancel();
        task.await.unwrap();
    }
}
