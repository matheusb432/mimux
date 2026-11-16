//! Follows whether the box the app calls still answers while the page is visible, and moves the
//! app to another box of the workspace in place when it does not: the route, then the streams and
//! queries, which reopen and refresh on the new box without a reload. When several boxes are
//! known, the first check also asks the others, so a launch on a box that is off moves at once.

use std::collections::BTreeMap;

use futures_util::{
    FutureExt as _, StreamExt as _,
    future::{AbortHandle, Abortable, Either, select},
};
use leptos::{prelude::*, task::spawn_local};
use leptos_fetch::QueryClient;
use mimux_models::{GatewayMachine, connections::ConnectionOrigin};
use mimux_transport::Millis;

use super::{
    authentication_gate::ConnectionSession,
    connection_status::{AuthenticationState, OtherBoxes},
    gateway::Gateway,
    gateway_checks::{BoxCheck, check_box_at, choose_answering_box},
    gateway_choice::{
        BoxProbe, GatewayCandidates, GatewayCheck, GatewayReachability, LAUNCH_FIRST_BOX_GRACE_MS,
        LEFT_BOX_CHECK_INTERVAL_MS, ReachabilityVerdict,
    },
    workspace_boxes::BoxReachability,
};
use crate::shared::foreground::{ForegroundContext, ForegroundEvent, now_ms};

impl From<BoxProbe> for BoxReachability {
    fn from(probe: BoxProbe) -> Self {
        match probe {
            BoxProbe::Pending => Self::Checking,
            BoxProbe::Paired => Self::Answering,
            BoxProbe::Unpaired => Self::Unpaired,
            BoxProbe::Unreachable => Self::Silent,
        }
    }
}

#[derive(Clone, Debug)]
enum CheckRequest {
    /// Checks the box the app calls, and the others when it does not answer.
    Gateway,
    /// Checks every box, as Connections does when it opens.
    Every,
    /// Moves the app to the box at this origin once it answers and recognizes the app, as the user
    /// asked in Connections.
    Use(ConnectionOrigin),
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
    requests: StoredValue<Option<futures_channel::mpsc::UnboundedSender<CheckRequest>>>,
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
        if let Some(answer) = &check.answer
            && let Some(machine) = &answer.machine
        {
            gateway.learn_workspace(origin, machine, &answer.peers);
        }
        if check.probe.answered()
            && self
                .left
                .try_with_untracked(|left| left.as_ref() == Some(origin))
                .unwrap_or_default()
        {
            self.left.try_set(None);
        }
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
    let status = GatewayReachabilityStatus {
        others: RwSignal::new(unchecked_others(gateway)),
        boxes: RwSignal::new(BTreeMap::new()),
        left: RwSignal::new(None),
        requests: StoredValue::new(Some(request_sender)),
    };
    refresh_after_moves(session, gateway);
    let foreground = expect_context::<ForegroundContext>();
    let (resumed_sender, resumed) = futures_channel::mpsc::unbounded::<CheckRequest>();
    let subscription = foreground.subscribe(move |event| {
        if let ForegroundEvent::Resumed = event {
            let _ = resumed_sender.unbounded_send(CheckRequest::Gateway);
        }
    });
    let (abort, registration) = AbortHandle::new_pair();
    let watcher = ReachabilityWatcher {
        gateway,
        session,
        status,
        foreground,
        wake: futures_util::stream::select(resumed, requests),
        reachability: GatewayReachability::default(),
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
        if request.is_some() {
            *left_checked_at = None;
        }
        match request {
            Some(CheckRequest::Every) => self.check_every_box().await,
            Some(CheckRequest::Use(origin)) => self.use_box(&origin).await,
            Some(CheckRequest::Gateway) | None => {}
        }
        match self.check_gateway().await {
            ReachabilityVerdict::Answering => self.recover(),
            ReachabilityVerdict::Doubtful => self.check_others().await,
            ReachabilityVerdict::Unreachable => self.leave_unreachable_box().await,
        }
        let left = self.status.left.get_untracked();
        let due = left_checked_at.is_none_or(|checked_at| {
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

    async fn check_gateway(&mut self) -> ReachabilityVerdict {
        let origin = self.gateway.origin_untracked();
        let started_at = now_ms();
        let check = check_box_at(&origin).await;
        self.status.record(self.gateway, &origin, &check);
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
        let machine = self
            .gateway
            .boxes_untracked()
            .get(origin)
            .and_then(|known| known.machine.clone());
        if self.gateway.move_to(origin, GatewayMachine::new(machine)) {
            self.status.left.try_set(left);
        }
    }
}
