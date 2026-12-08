//! Follows whether the box the app calls still answers while the page is visible, and moves the
//! app to another box of the workspace in place when it does not: the route, then the streams and
//! queries, which reopen and refresh on the new box without a reload. When several boxes are
//! known, the first check also asks the others, so a launch on a box that is off moves at once.

use std::{cell::Cell, collections::BTreeMap, rc::Rc};

use futures_util::{
    FutureExt as _, StreamExt as _,
    future::{AbortHandle, Abortable, Either, select},
};
use leptos::{prelude::*, task::spawn_local};
use leptos_fetch::QueryClient;
use mimux_models::connections::ConnectionOrigin;
use mimux_transport::{Millis, limits::STREAM_CONNECTION_OPEN_TIMEOUT_MS};

use super::{
    authentication_gate::ConnectionSession,
    connection_status::{AnnouncedDown, AuthenticationState, GatewayAnswer, OtherBoxes},
    device_lock::DeviceLock,
    gateway::Gateway,
    gateway_checks::{BoxCheck, check_box_at, choose_answering_box},
    gateway_choice::{
        BoxProbe, GatewayCandidates, GatewayCheck, GatewayReachability, LAUNCH_FIRST_BOX_GRACE_MS,
        LEFT_BOX_CHECK_INTERVAL_MS, ReachabilityVerdict,
    },
    workspace_boxes::BoxReachability,
};
use crate::shared::{
    foreground::{ForegroundContext, ForegroundEvent, now_ms},
    snapshot_store::{SnapshotStore, snapshot_format::SnapshotEntryName},
    streaming::{SessionGeneration, SessionSince, going_down::GoingDown},
};

const SESSION_OPEN_POLL_MS: u32 = 250;
const GATEWAY_ANSWER_SNAPSHOT: SnapshotEntryName = SnapshotEntryName::new("gateway.answered");
/// Spaces the recorded answers of the box the app calls, each of which saves the snapshot.
const GATEWAY_ANSWER_RECORD_SPACING_MS: i64 = 60_000;

/// When the box the app calls last answered it, as the snapshot keeps it.
#[derive(Clone, PartialEq, prost::Message)]
struct SavedGatewayAnswer {
    #[prost(string, tag = "1")]
    machine: String,
    #[prost(int64, tag = "2")]
    answered_at_unix_millis: i64,
}

impl SavedGatewayAnswer {
    fn new(answer: &GatewayAnswer) -> Self {
        Self {
            machine: answer.machine.clone(),
            answered_at_unix_millis: answer.at.unix_millis(),
        }
    }

    fn decode(self) -> Option<GatewayAnswer> {
        (!self.machine.is_empty()).then(|| GatewayAnswer {
            machine: self.machine,
            at: mimux_models::RemoteHostTime::from_unix_millis(self.answered_at_unix_millis),
        })
    }
}

impl From<BoxProbe> for BoxReachability {
    fn from(probe: BoxProbe) -> Self {
        match probe {
            BoxProbe::Pending => Self::Checking,
            BoxProbe::Paired => Self::Answering,
            BoxProbe::Unpaired => Self::Unpaired,
            BoxProbe::Locked => Self::Locked,
            BoxProbe::Unreachable => Self::Silent,
        }
    }
}

#[derive(Clone, Debug)]
enum CheckRequest {
    /// Checks the box the app calls, and the others when it does not answer.
    Gateway,
    /// Checks the box the app calls as [`Self::Gateway`] does, unless a stream session to it
    /// shows that it answers.
    Resumed,
    /// Checks every box, as Connections does when it opens.
    Every,
    /// Moves the app to the box at this origin once it answers and recognizes the app, as the user
    /// asked in Connections.
    Use(ConnectionOrigin),
    /// A box the app reached said it is going to sleep or shutting down, so the app leaves it at
    /// once.
    GoingDown(GoingDown),
}

/// What the box at `origin` announced as it went down while the app called it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct BoxAnnouncedDown {
    pub(crate) origin: ConnectionOrigin,
    pub(crate) down: AnnouncedDown,
}

/// Reachability the connection status and Connections show, and a way to check again at once.
#[derive(Clone, Copy)]
pub(crate) struct GatewayReachabilityStatus {
    /// What the app knows about the boxes besides the one it calls.
    pub(crate) others: RwSignal<OtherBoxes>,
    /// What the app last learned about each box, by origin.
    pub(crate) boxes: RwSignal<BTreeMap<ConnectionOrigin, BoxReachability>>,
    /// The box the app moved away from because it stopped answering, until it answers again.
    pub(crate) left: RwSignal<Option<ConnectionOrigin>>,
    /// The box that announced it went down as the app called it, the one the app left or the one
    /// it still calls when no other box answered, with what it announced, until it answers again.
    pub(crate) announced: RwSignal<Option<BoxAnnouncedDown>>,
    /// When the box the app calls last answered it, kept across launches.
    pub(crate) gateway_answer: RwSignal<Option<GatewayAnswer>>,
    requests: StoredValue<Option<futures_channel::mpsc::UnboundedSender<CheckRequest>>>,
    device_lock: Option<DeviceLock>,
}

impl GatewayReachabilityStatus {
    /// Checks the box the app calls and, when it does not answer, the others, without waiting
    /// for the next scheduled check.
    pub(crate) fn check_now(self) {
        self.request(CheckRequest::Gateway);
    }

    /// Checks every box now.
    pub(crate) fn check_every_box(self) {
        self.request(CheckRequest::Every);
    }

    /// Moves the app to the box at `origin` once a check finds that it answers and recognizes the
    /// app; the app then stays there while it answers, as after any move.
    pub(crate) fn use_box(self, origin: ConnectionOrigin) {
        self.request(CheckRequest::Use(origin));
    }

    fn request(self, request: CheckRequest) {
        self.requests.try_with_value(|sender| {
            if let Some(sender) = sender {
                let _ = sender.unbounded_send(request);
            }
        });
    }

    fn record(self, gateway: Gateway, origin: &ConnectionOrigin, check: &BoxCheck) {
        self.boxes.try_update(|boxes| {
            boxes.insert(origin.clone(), check.probe.into());
        });
        if let Some(answer) = &check.answer {
            gateway.learn_from_answer(
                origin,
                answer.lock,
                answer.machine.as_ref(),
                &answer.peers,
                answer.wake_relay.as_ref(),
            );
        }
        if let (Some(lock), Some(answer)) = (self.device_lock, check.lock()) {
            lock.learn(origin, answer);
        }
        if check.probe.answered()
            && self
                .left
                .try_with_untracked(|left| left.as_ref() == Some(origin))
                .unwrap_or_default()
        {
            self.left.try_set(None);
        }
        if check.probe.answered() {
            self.forget_announcement_of(origin);
        }
    }

    /// Forgets what the box at `origin` announced, once it answers again.
    fn forget_announcement_of(self, origin: &ConnectionOrigin) {
        let announced_by_origin = self
            .announced
            .try_with_untracked(|announced| {
                announced
                    .as_ref()
                    .is_some_and(|announced| announced.origin == *origin)
            })
            .unwrap_or_default();
        if announced_by_origin {
            self.announced.try_set(None);
        }
    }

    /// Records that the box the app calls answered, at most once within the spacing.
    fn record_gateway_answer(self, gateway: Gateway) {
        let at = mimux_models::RemoteHostTime::from_unix_millis(
            num_traits::ToPrimitive::to_i64(&js_sys::Date::now()).unwrap_or_default(),
        );
        let machine = gateway.name_untracked();
        let recent = self
            .gateway_answer
            .try_with_untracked(|answer| {
                answer.as_ref().is_some_and(|answer| {
                    answer.machine == machine
                        && at.unix_millis().saturating_sub(answer.at.unix_millis())
                            < GATEWAY_ANSWER_RECORD_SPACING_MS
                })
            })
            .unwrap_or_default();
        if !recent {
            self.gateway_answer
                .try_set(Some(GatewayAnswer { machine, at }));
        }
        self.forget_announcement_of(&gateway.origin_untracked());
    }

    fn mark_checking(self, origins: impl IntoIterator<Item = ConnectionOrigin>) {
        self.boxes.try_update(|boxes| {
            for origin in origins {
                boxes.insert(origin, BoxReachability::Checking);
            }
        });
    }
}

/// Starts following reachability, checking every known box first when the app mounted without
/// knowing which one answers, and refreshing the app in place whenever it moves.
pub(super) fn follow_gateway_reachability(
    session: ConnectionSession,
    gateway: Gateway,
    choose_at_launch: bool,
) -> GatewayReachabilityStatus {
    let (request_sender, requests) = futures_channel::mpsc::unbounded::<CheckRequest>();
    let snapshot = use_context::<SnapshotStore>();
    let status = GatewayReachabilityStatus {
        others: RwSignal::new(unchecked_others(gateway)),
        boxes: RwSignal::new(BTreeMap::new()),
        left: RwSignal::new(None),
        announced: RwSignal::new(None),
        gateway_answer: RwSignal::new(
            snapshot
                .and_then(|snapshot| {
                    snapshot.restore_record::<SavedGatewayAnswer>(GATEWAY_ANSWER_SNAPSHOT)
                })
                .and_then(SavedGatewayAnswer::decode),
        ),
        requests: StoredValue::new(Some(request_sender)),
        device_lock: use_context::<DeviceLock>(),
    };
    if let Some(snapshot) = snapshot {
        let answer = status.gateway_answer;
        snapshot.follow(
            GATEWAY_ANSWER_SNAPSHOT,
            move || answer.track(),
            move || {
                answer
                    .try_with_untracked(|answer| answer.as_ref().map(SavedGatewayAnswer::new))
                    .flatten()
            },
        );
    }
    refresh_after_moves(session, gateway);
    let foreground = expect_context::<ForegroundContext>();
    let (resumed_sender, resumed) = futures_channel::mpsc::unbounded::<CheckRequest>();
    let hidden_session = Rc::new(Cell::new(None));
    let subscription = foreground.subscribe({
        let hidden_session = Rc::clone(&hidden_session);
        move |event| match event {
            ForegroundEvent::Hidden => {
                hidden_session.set(crate::shared::streaming::open_session_generation());
            }
            ForegroundEvent::Resumed => {
                let _ = resumed_sender.unbounded_send(CheckRequest::Resumed);
            }
        }
    });
    let (notices_abort, notices_registration) = AbortHandle::new_pair();
    let mut notices = crate::shared::streaming::going_down::going_down_notices();
    let notice_requests = request_sender_for_notices(status);
    spawn_local(
        Abortable::new(
            async move {
                while let Some(going_down) = notices.next().await {
                    notice_requests(CheckRequest::GoingDown(going_down));
                }
            },
            notices_registration,
        )
        .map(|_| ()),
    );
    on_cleanup(move || notices_abort.abort());
    let (abort, registration) = AbortHandle::new_pair();
    let watcher = ReachabilityWatcher {
        gateway,
        session,
        status,
        foreground,
        wake: futures_util::stream::select(resumed, requests),
        reachability: GatewayReachability::default(),
        hidden_session,
    };
    spawn_local(
        Abortable::new(
            async move {
                let _subscription = subscription;
                watcher.run(choose_at_launch).await;
            },
            registration,
        )
        .map(|_| ()),
    );
    on_cleanup(move || abort.abort());
    status
}

/// Sends each request to the watcher of `status` while it follows reachability.
fn request_sender_for_notices(status: GatewayReachabilityStatus) -> impl Fn(CheckRequest) {
    move |request| status.request(request)
}

/// Refreshes everything the app shows after it moves to another box or learns the name of the one
/// it calls: the stream session closes so every stream reopens on the box, every query refreshes
/// in place, and the pairing is checked there.
fn refresh_after_moves(session: ConnectionSession, gateway: Gateway) {
    let query_client = expect_context::<QueryClient>();
    let foreground = expect_context::<ForegroundContext>();
    Effect::new(move |previous: Option<u64>| {
        let generation = gateway.generation();
        if previous.is_some_and(|previous| previous != generation) {
            crate::shared::streaming::shutdown();
            query_client.invalidate_all_queries();
            foreground.reconnect();
            session.retry();
        }
        generation
    });
}

/// What the app knows about the other boxes before checking them.
fn unchecked_others(gateway: Gateway) -> OtherBoxes {
    if gateway.boxes_untracked().has_others() {
        OtherBoxes::Unchecked
    } else {
        OtherBoxes::NoneKnown
    }
}

struct ReachabilityWatcher {
    gateway: Gateway,
    session: ConnectionSession,
    status: GatewayReachabilityStatus,
    foreground: ForegroundContext,
    /// Page returns and requests to check at once.
    wake: futures_util::stream::Select<
        futures_channel::mpsc::UnboundedReceiver<CheckRequest>,
        futures_channel::mpsc::UnboundedReceiver<CheckRequest>,
    >,
    reachability: GatewayReachability,
    /// The stream session open when the page was last hidden, which a return cannot trust.
    hidden_session: Rc<Cell<Option<SessionGeneration>>>,
}

impl ReachabilityWatcher {
    async fn run(mut self, choose_at_launch: bool) {
        if choose_at_launch && self.gateway.boxes_untracked().has_others() {
            self.choose_at_launch().await;
        }
        let mut left_checked_at = None::<Millis>;
        loop {
            self.follow_once(&mut left_checked_at).await;
        }
    }

    fn candidates(&self) -> GatewayCandidates {
        let boxes = self.gateway.boxes_untracked();
        GatewayCandidates::new(
            &self.gateway.origin_untracked(),
            &self.gateway.page(),
            boxes.iter().map(|known| &known.origin),
        )
    }

    /// Checks every known box as the app starts on the one it called last, giving that one
    /// priority for a grace period, and moves to another that answers when it does not.
    async fn choose_at_launch(&mut self) {
        self.wait_until_visible().await;
        let started_at = now_ms();
        let candidates = self.candidates();
        self.status.mark_checking(candidates.unchecked().cloned());
        let (gateway, status) = (self.gateway, self.status);
        let first = self.gateway.origin_untracked();
        let chosen =
            choose_answering_box(candidates, LAUNCH_FIRST_BOX_GRACE_MS, |origin, check| {
                status.record(gateway, origin, check);
            })
            .await;
        let answered = chosen
            .check
            .as_ref()
            .is_some_and(|check| check.probe.answered());
        if chosen.origin != first && answered {
            let first_silent = self
                .status
                .boxes
                .with_untracked(|boxes| boxes.get(&first) == Some(&BoxReachability::Silent));
            self.move_to(&chosen.origin, first_silent.then_some(first));
        }
        if answered {
            self.reachability.record(GatewayCheck {
                probe: BoxProbe::Paired,
                started_at,
                finished_at: now_ms(),
            });
            self.status.others.try_set(unchecked_others(self.gateway));
        } else {
            self.status.others.try_set(OtherBoxes::Silent);
            // Every box failed its check, so the outage needs no confirmation.
            self.reachability = GatewayReachability::unreachable();
        }
    }

    /// Checks the box the app calls once, and the box it left when due.
    async fn follow_once(&mut self, left_checked_at: &mut Option<Millis>) {
        let streaming = crate::shared::streaming::is_session_open();
        let request = self
            .wait(self.reachability.next_check_delay(streaming))
            .await;
        if let Some(CheckRequest::GoingDown(going_down)) = request {
            self.leave_announcing_box(going_down, left_checked_at).await;
            return;
        }
        if request.is_some() {
            *left_checked_at = None;
        }
        // A session that opened during the wait, or after the page was hidden, shows the box
        // answers; one open before an uneventful wait or the hide shows only that it has not
        // closed yet.
        let session_answers = match request {
            Some(CheckRequest::Resumed) => {
                self.stream_session_answers(
                    self.hidden_session.get(),
                    STREAM_CONNECTION_OPEN_TIMEOUT_MS,
                )
                .await
            }
            None if !streaming => self.stream_session_answers(None, 0).await,
            Some(_) | None => false,
        };
        match request {
            Some(CheckRequest::Every) => self.check_every_box().await,
            Some(CheckRequest::Use(origin)) => self.use_box(&origin).await,
            Some(CheckRequest::Gateway | CheckRequest::Resumed | CheckRequest::GoingDown(_))
            | None => {}
        }
        if session_answers {
            self.status.record_gateway_answer(self.gateway);
        } else {
            match self.check_gateway().await {
                ReachabilityVerdict::Answering => self.recover(),
                ReachabilityVerdict::Doubtful => self.check_others().await,
                ReachabilityVerdict::Unreachable => self.leave_unreachable_box().await,
            }
        }
        let left = self.status.left.get_untracked();
        // A box that announced it goes down may answer for a moment longer, which says nothing
        // of its return.
        let announced_recently = self
            .status
            .announced
            .get_untracked()
            .filter(|announced| left.as_ref() == Some(&announced.origin))
            .is_some_and(|announced| {
                let now = num_traits::ToPrimitive::to_i64(&js_sys::Date::now()).unwrap_or_default();
                now.saturating_sub(announced.down.at.unix_millis())
                    < i64::try_from(LEFT_BOX_CHECK_INTERVAL_MS).unwrap_or(i64::MAX)
            });
        let due = !announced_recently
            && left_checked_at.is_none_or(|checked_at| {
                now_ms().saturating_sub(checked_at) >= LEFT_BOX_CHECK_INTERVAL_MS
            });
        if let Some(left) = left
            && due
        {
            *left_checked_at = Some(now_ms());
            let check = check_box_at(&left).await;
            self.status.record(self.gateway, &left, &check);
        }
    }

    /// Whether a stream session to the box the app calls, opened after `earlier`, shows that it
    /// still answers, waiting up to `wait_ms` for one to open while none is. Opening a session
    /// takes a request the box authenticates, and its closing ends the next wait, which then
    /// checks the box.
    async fn stream_session_answers(
        &self,
        earlier: Option<SessionGeneration>,
        wait_ms: Millis,
    ) -> bool {
        if !self.reachability.trusts_stream_session()
            || self.session.state.try_get_untracked() != Some(AuthenticationState::Paired)
            || !crate::shared::streaming::webtransport_available()
        {
            return false;
        }
        let started_at = now_ms();
        loop {
            match crate::shared::streaming::session_since(earlier) {
                SessionSince::Opened => return true,
                SessionSince::Kept => return false,
                SessionSince::Closed if now_ms().saturating_sub(started_at) >= wait_ms => {
                    return false;
                }
                SessionSince::Closed => {
                    gloo_timers::future::TimeoutFuture::new(SESSION_OPEN_POLL_MS).await;
                }
            }
        }
    }

    async fn check_gateway(&mut self) -> ReachabilityVerdict {
        let origin = self.gateway.origin_untracked();
        let started_at = now_ms();
        let check = check_box_at(&origin).await;
        if let Some(answer) = &check.answer {
            crate::shared::wire_contract::report_server_contract(&answer.wire_contract);
        }
        self.status.record(self.gateway, &origin, &check);
        if check.probe.answered() {
            self.status.record_gateway_answer(self.gateway);
        }
        self.reachability.record(GatewayCheck {
            probe: check.probe,
            started_at,
            finished_at: now_ms(),
        })
    }

    async fn check_every_box(&self) {
        let origins = self
            .gateway
            .boxes_untracked()
            .iter()
            .map(|known| known.origin.clone())
            .collect::<Vec<_>>();
        self.status.mark_checking(origins.iter().cloned());
        let checks = origins.into_iter().map(|origin| async move {
            let check = check_box_at(&origin).await;
            (origin, check)
        });
        for (origin, check) in futures_util::future::join_all(checks).await {
            self.status.record(self.gateway, &origin, &check);
        }
    }

    /// Moves to the box at `origin` when it answers and recognizes this app.
    async fn use_box(&mut self, origin: &ConnectionOrigin) {
        if *origin == self.gateway.origin_untracked() {
            return;
        }
        self.status.mark_checking([origin.clone()]);
        let check = check_box_at(origin).await;
        self.status.record(self.gateway, origin, &check);
        if check.probe == BoxProbe::Paired {
            self.move_to(origin, None);
            self.reachability = GatewayReachability::default();
        }
    }

    /// Learns whether another box answers while the one the app calls does not, so the status
    /// can tell that box's outage from the phone's, once per outage or request.
    async fn check_others(&self) {
        if self.status.others.try_get_untracked() != Some(OtherBoxes::Unchecked) {
            return;
        }
        self.status.others.try_set(OtherBoxes::Checking);
        let others = match self.answering_alternative().await {
            Some(_) => OtherBoxes::Answering,
            None => OtherBoxes::Silent,
        };
        self.status.others.try_set(others);
    }

    /// Leaves the box the app calls at once, without the checks that confirm an outage, when it
    /// is the box that said it goes down, keeping what it said for the status, also when no other
    /// box answers, and not checking a box it left again before the usual interval, since it may
    /// answer until it is down.
    async fn leave_announcing_box(
        &mut self,
        going_down: GoingDown,
        left_checked_at: &mut Option<Millis>,
    ) {
        let current = self.gateway.name_untracked();
        if going_down
            .gateway
            .name()
            .is_some_and(|machine| machine.as_ref() != current)
        {
            return;
        }
        let origin = self.gateway.origin_untracked();
        self.reachability.record_announced_away(now_ms());
        self.leave_unreachable_box().await;
        self.status.announced.try_set(Some(BoxAnnouncedDown {
            origin: origin.clone(),
            down: AnnouncedDown {
                down: going_down.down,
                at: going_down.at,
            },
        }));
        if self.status.left.get_untracked() == Some(origin) {
            *left_checked_at = Some(now_ms());
        }
    }

    /// Reports the outage and moves to another box that answers and recognizes this app.
    async fn leave_unreachable_box(&mut self) {
        self.session
            .state
            .try_set(AuthenticationState::Disconnected);
        if !self.gateway.boxes_untracked().has_others() {
            self.status.others.try_set(OtherBoxes::NoneKnown);
            return;
        }
        self.status.others.try_set(OtherBoxes::Checking);
        if let Some(origin) = self.answering_alternative().await {
            self.status.others.try_set(OtherBoxes::Answering);
            let left = self.gateway.origin_untracked();
            self.move_to(&origin, Some(left));
            self.reachability = GatewayReachability::default();
        } else {
            self.status.others.try_set(OtherBoxes::Silent);
        }
    }

    /// Waits `delay_ms` while the page is visible, and returns early with the request when the
    /// page returns to the foreground or a check is requested. A page hidden during the delay is
    /// checked only once it returns. The stream session closing ends the wait too, since it may
    /// report the box's loss.
    async fn wait(&mut self, delay_ms: Millis) -> Option<CheckRequest> {
        if let Some(request) = self.wait_until_visible().await {
            return Some(request);
        }
        let timeout =
            gloo_timers::future::TimeoutFuture::new(u32::try_from(delay_ms).unwrap_or(u32::MAX));
        let session_closed = std::pin::pin!(crate::shared::streaming::session_closed());
        let interrupted = select(timeout, session_closed);
        match select(self.wake.next(), interrupted).await {
            Either::Left((request, _)) => {
                self.status.others.try_set(unchecked_others(self.gateway));
                request
            }
            Either::Right(_) => self.wait_until_visible().await,
        }
    }

    /// Returns the request that woke a hidden page, if it had to return to the foreground first.
    async fn wait_until_visible(&mut self) -> Option<CheckRequest> {
        let mut woken = None;
        while !self.foreground.is_visible_untracked() {
            match self.wake.next().await {
                Some(request) => woken = Some(request),
                None => std::future::pending::<()>().await,
            }
        }
        woken
    }

    /// Restores an app that lost its box, rechecking it through the authentication gate.
    fn recover(&self) {
        self.status.others.try_set(unchecked_others(self.gateway));
        if self.session.state.try_get_untracked() == Some(AuthenticationState::Disconnected) {
            self.session.retry();
        }
    }

    async fn answering_alternative(&self) -> Option<ConnectionOrigin> {
        let current = self.gateway.origin_untracked();
        let mut candidates = self.candidates();
        candidates.record(&current, BoxProbe::Unreachable);
        let (gateway, status) = (self.gateway, self.status);
        let chosen = choose_answering_box(candidates, 0, |origin, check| {
            status.record(gateway, origin, check);
        })
        .await;
        let paired = chosen
            .check
            .is_some_and(|check| check.probe == BoxProbe::Paired);
        (chosen.origin != current && paired).then_some(chosen.origin)
    }

    /// Moves every call to `origin`, noting `left`, the box the app leaves because it stopped
    /// answering.
    fn move_to(&self, origin: &ConnectionOrigin, left: Option<ConnectionOrigin>) {
        if self
            .gateway
            .move_to(origin, self.gateway.known_machine(origin))
        {
            self.status.left.try_set(left);
        }
    }
}
