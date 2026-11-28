//! Tells the other boxes and the clients this server serves when this machine goes to sleep,
//! shuts down, or wakes, as logind reports it.
//!
//! The network goes down in the same moment the machine decides to sleep, so what goes out has to
//! leave first and is best effort: the `power` presence list starts on the streams the peers
//! already hold open, then each client gets a notice and its connection closes, both from memory,
//! and the machine is let go once every stream handed the list on and every client was closed,
//! or after a bound well inside logind's delay limit, whatever failed. Peers that miss the
//! announcement infer the outage as before.

use std::{future::Future, sync::Arc, time::Duration};

use mimux_application::ports::{PowerEvent, PowerEventSource, PowerEvents};
use mimux_models::{RemoteHostPowerChangeKind, RemoteHostPowerDown};
use mimux_wire::host_power::{HostPowerAnnouncement, StreamConnectionNotice, power_presence};
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use crate::{
    retry_delay::RetryDelay, state::AppState, webtransport::TransportRuntime,
    workspace_replication::PresenceRevision,
};

/// Bounds the work logind waits for before the machine goes down, from logind's signal on, which
/// includes learning why the machine goes down.
const GOING_DOWN_DURATION_MAX: Duration = Duration::from_millis(1_500);
/// Retries reaching logind after it was lost or could not be reached.
const REOPEN_DELAY_MIN: Duration = Duration::from_secs(1);
const REOPEN_DELAY_MAX: Duration = Duration::from_mins(5);

/// What announcing a power change does, apart from deciding its order and bounds.
pub(crate) trait PowerAnnouncer: Send + Sync + 'static {
    /// Publishes `announcement` as this box's `power` presence list, returning its revision, or
    /// `None` when it could not.
    fn publish(&self, announcement: HostPowerAnnouncement) -> Option<PresenceRevision>;

    /// Resolves once every stream to a peer handed on `revision`.
    fn peers_handed(&self, revision: PresenceRevision) -> impl Future<Output = ()> + Send;

    /// Tells every client this box goes down and closes its connection.
    fn close_clients(&self, notice: StreamConnectionNotice);

    /// Resolves once no client connection is open.
    fn clients_closed(&self) -> impl Future<Output = ()> + Send;

    /// Takes this box back up: clients connect again and the waits on every peer start again.
    fn back_up(&self);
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
    Down,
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
                if last_announced == Announced::Down {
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
        let event = tokio::select! {
            () = cancellation.cancelled() => return Followed::Stopped,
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
            Announced::Down
        }
        PowerEvent::Woke => wake(announcer),
    }
}

/// Announces this machine woke and takes the box back up.
fn wake(announcer: &impl PowerAnnouncer) -> Announced {
    announcer.publish(HostPowerAnnouncement {
        kind: RemoteHostPowerChangeKind::Woke,
        sent_at_unix_millis: crate::workspace_replication::now_unix_millis(),
    });
    announcer.back_up();
    tracing::info!("this machine is back up, as the other boxes were told");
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
    let sent_at_unix_millis = crate::workspace_replication::now_unix_millis();
    let revision = announcer.publish(HostPowerAnnouncement {
        kind: RemoteHostPowerChangeKind::Down(down),
        sent_at_unix_millis,
    });
    announcer.close_clients(StreamConnectionNotice::GoingDown {
        down,
        sent_at_unix_millis,
    });
    let finished = tokio::select! {
        () = cancellation.cancelled() => false,
        finished = tokio::time::timeout_at(deadline, async {
            let peers_handed = async {
                if let Some(revision) = revision {
                    announcer.peers_handed(revision).await;
                }
            };
            tokio::join!(peers_handed, announcer.clients_closed());
        }) => finished.is_ok(),
    };
    tracing::info!(
        ?down,
        elapsed_ms = u64::try_from(signaled_at.elapsed().as_millis()).unwrap_or(u64::MAX),
        finished,
        "this machine goes down; the other boxes and its clients were told"
    );
    drop(hold);
}

/// Announces through this server's replication presence and WebTransport listener.
pub(crate) struct ServerPowerAnnouncer {
    pub(crate) state: AppState,
    pub(crate) transport: Arc<TransportRuntime>,
}

impl PowerAnnouncer for ServerPowerAnnouncer {
    fn publish(&self, announcement: HostPowerAnnouncement) -> Option<PresenceRevision> {
        match power_presence(announcement) {
            Ok(list) => Some(self.state.workspace.presence().publish(list)),
            Err(error) => {
                tracing::warn!(
                    error = format!("{:#}", anyhow::Error::from(error)),
                    "this machine's power announcement fits no presence list"
                );
                None
            }
        }
    }

    async fn peers_handed(&self, revision: PresenceRevision) {
        self.state.workspace.presence().delivered(revision).await;
    }

    fn close_clients(&self, notice: StreamConnectionNotice) {
        self.transport.announce_going_down(notice);
    }

    async fn clients_closed(&self) {
        self.transport.connections_closed().await;
    }

    fn back_up(&self) {
        self.transport.announce_up();
        self.state.remote_hosts.observe_resumed();
        self.state.workspace.request_sync();
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use mimux_application::ports::PowerEventsError;
    use mimux_models::RemoteHostSleepReason;
    use tokio::sync::{mpsc, watch};

    use super::*;

    const IDLE: RemoteHostPowerDown = RemoteHostPowerDown::Sleep(RemoteHostSleepReason::Idle);

    #[derive(Clone, Debug, Eq, PartialEq)]
    enum Step {
        Published(RemoteHostPowerChangeKind),
        ClientsClosed(RemoteHostPowerDown),
        BackUp,
        Released,
    }

    /// Records each step; peers hand the list on, and clients close, once the test says so.
    #[derive(Clone)]
    struct FakeAnnouncer {
        steps: Arc<Mutex<Vec<(Step, Instant)>>>,
        peers_handed: watch::Sender<bool>,
        clients_closed: watch::Sender<bool>,
    }

    impl FakeAnnouncer {
        fn new() -> Self {
            Self {
                steps: Arc::default(),
                peers_handed: watch::Sender::new(false),
                clients_closed: watch::Sender::new(false),
            }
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
            self.steps
                .lock()
                .unwrap()
                .iter()
                .find(|(step, _)| *step == Step::Released)
                .map(|(_, at)| at.duration_since(start))
        }
    }

    impl PowerAnnouncer for FakeAnnouncer {
        fn publish(&self, announcement: HostPowerAnnouncement) -> Option<PresenceRevision> {
            self.record(Step::Published(announcement.kind));
            Some(PresenceRevision::default())
        }

        async fn peers_handed(&self, _revision: PresenceRevision) {
            let _ = self
                .peers_handed
                .subscribe()
                .wait_for(|handed| *handed)
                .await;
        }

        fn close_clients(&self, notice: StreamConnectionNotice) {
            let StreamConnectionNotice::GoingDown { down, .. } = notice;
            self.record(Step::ClientsClosed(down));
        }

        async fn clients_closed(&self) {
            let _ = self
                .clients_closed
                .subscribe()
                .wait_for(|closed| *closed)
                .await;
        }

        fn back_up(&self) {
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
            let sent = self.events.send(PowerEvent::GoingDown {
                down: IDLE,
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
        following.announcer.peers_handed.send_replace(true);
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
        following.announcer.peers_handed.send_replace(true);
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
