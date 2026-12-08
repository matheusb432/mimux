//! The box the app calls now. Every box of the workspace serves the same workspace, so the app
//! calls whichever answers through one shared route that every client clone follows, and moves it
//! in place: see [`super::gateway_monitor`].

use leptos::prelude::*;
use mimux_client::{
    MimuxClient,
    gateway_route::{GatewayDestination, GatewayRoute},
};
use mimux_models::{
    GatewayMachine, MachineName,
    connections::{
        ConnectionOrigin, WorkspaceGateway,
        device_lock::UnlockToken,
        wake_relay::{WakeRelay, WakeRelayAddress},
    },
};

use super::{
    device_credential,
    device_lock::{self, LockAnswer},
    workspace_boxes::{self, WorkspaceBox, WorkspaceBoxes},
};
use crate::views::home_phone::kept_relay;

#[derive(Debug, thiserror::Error)]
pub(crate) enum GatewayClientError {
    #[cfg(not(target_arch = "wasm32"))]
    #[error("the native gRPC channel could not be created")]
    NativeChannel(#[from] tonic::transport::Error),
}

/// The box the app calls, the boxes it could call instead, and the route the application client
/// follows to the first.
#[derive(Clone, Copy)]
pub(crate) struct Gateway {
    page: StoredValue<ConnectionOrigin>,
    origin: RwSignal<ConnectionOrigin>,
    machine: RwSignal<GatewayMachine>,
    /// Counts moves to another box or learning the box's name, after each of which the app
    /// refreshes what it shows.
    generation: RwSignal<u64>,
    /// Counts changes of the credential calls carry, after each of which what the previous
    /// credential's pairing opened, such as app grants, may end.
    credential_generation: RwSignal<u64>,
    boxes: RwSignal<WorkspaceBoxes>,
    answers: RwSignal<LearnedAnswers>,
    route: StoredValue<GatewayRoute>,
}

/// What the boxes' authentication answers taught beyond the boxes themselves, kept in one signal
/// so the gateway stays small enough to pass by value.
struct LearnedAnswers {
    /// The peers each box listed in its last authentication answer, by the box's origin, with
    /// whether that box can wake each.
    peers_by_box: Vec<(ConnectionOrigin, Vec<WorkspaceGateway>)>,
    /// The address of the wake relay the box the app calls named in its last authentication
    /// answer, kept from an earlier launch until it answers.
    wake_relay: Option<WakeRelayAddress>,
}

impl Gateway {
    /// Starts on the box the app called last, with the application client that follows it.
    pub(crate) fn start(page: ConnectionOrigin) -> Result<(Self, MimuxClient), GatewayClientError> {
        let boxes = WorkspaceBoxes::load(page.clone());
        let origin = workspace_boxes::last_gateway(&boxes);
        let machine =
            GatewayMachine::new(boxes.get(&origin).and_then(|known| known.machine.clone()));
        let route = GatewayRoute::new(destination(&origin, &machine));
        let client = route_client(&route)?;
        let gateway = Self {
            page: StoredValue::new(page),
            origin: RwSignal::new(origin),
            machine: RwSignal::new(machine),
            generation: RwSignal::new(0),
            credential_generation: RwSignal::new(0),
            boxes: RwSignal::new(boxes),
            answers: RwSignal::new(LearnedAnswers {
                peers_by_box: Vec::new(),
                wake_relay: kept_relay::load_wake_relay().map(|relay| relay.address),
            }),
            route: StoredValue::new(route),
        };
        Ok((gateway, client))
    }

    pub(crate) fn origin(self) -> ConnectionOrigin {
        self.origin.get()
    }

    pub(crate) fn origin_untracked(self) -> ConnectionOrigin {
        self.origin.get_untracked()
    }

    pub(crate) fn page(self) -> ConnectionOrigin {
        self.page.get_value()
    }

    pub(crate) fn machine(self) -> GatewayMachine {
        self.machine.get()
    }

    pub(crate) fn machine_untracked(self) -> GatewayMachine {
        self.machine.get_untracked()
    }

    pub(crate) fn generation(self) -> u64 {
        self.generation.get()
    }

    pub(crate) fn credential_generation(self) -> u64 {
        self.credential_generation.get()
    }

    pub(crate) fn boxes(self) -> WorkspaceBoxes {
        self.boxes.get()
    }

    pub(crate) fn boxes_untracked(self) -> WorkspaceBoxes {
        self.boxes.get_untracked()
    }

    /// The peers each box listed in its last authentication answer, by the box's origin.
    pub(crate) fn peers_by_box(self) -> Vec<(ConnectionOrigin, Vec<WorkspaceGateway>)> {
        self.answers.with(|answers| answers.peers_by_box.clone())
    }

    pub(crate) fn wake_relay(self) -> Option<WakeRelayAddress> {
        self.answers.with(|answers| answers.wake_relay.clone())
    }

    /// Labels `session` as the app shows it: by its name alone on the box the app calls, and with
    /// its machine elsewhere.
    pub(crate) fn session_label(self, session: &mimux_models::HostSession) -> String {
        self.machine
            .with(|machine| machine.relative_session(session).to_string())
    }

    /// Names the box the app calls, by its machine name once known.
    pub(crate) fn name(self) -> String {
        let origin = self.origin.get();
        self.boxes.with(|boxes| box_name(boxes, &origin))
    }

    pub(crate) fn name_untracked(self) -> String {
        let origin = self.origin.get_untracked();
        self.boxes.with_untracked(|boxes| box_name(boxes, &origin))
    }

    pub(crate) fn name_of(self, origin: &ConnectionOrigin) -> String {
        self.boxes.with_untracked(|boxes| box_name(boxes, origin))
    }

    /// Whether the app calls the box that served the page.
    pub(crate) fn is_page_box(self) -> bool {
        self.origin.get_untracked() == self.page.get_value()
    }

    /// Whether calls must authorize themselves with the bearer credential, which media elements
    /// and other plain URL loads cannot send: the page's box also holds its cookie, but a device
    /// with a passcode must prove its unlock on every call, which only the bearer path carries.
    pub(crate) fn uses_bearer_credential(self) -> bool {
        !self.is_page_box() || device_lock::passcode_marker::is_set()
    }

    /// Has every call prove the device unlocked with `token`, or prove nothing without one.
    pub(crate) fn set_unlock(self, token: Option<&UnlockToken>) {
        self.route.with_value(|route| route.set_unlock(token));
    }

    /// The `Mimux-Unlock` value calls send now, for requests sent apart from the client.
    pub(crate) fn unlock_header(self) -> Option<String> {
        self.route
            .with_value(GatewayRoute::unlock)
            .and_then(|unlock| unlock.to_str().ok().map(str::to_owned))
    }

    /// Calls `observer` with the endpoint of each box that refuses a call because the device must
    /// unlock first.
    pub(crate) fn observe_device_locked(self, observer: impl Fn(&str) + Send + Sync + 'static) {
        self.route
            .with_value(|route| route.observe_device_locked(observer));
    }

    /// Reports that the box at `origin` refused a request sent apart from the client because the
    /// device must unlock first.
    pub(crate) fn report_device_locked(self, origin: &ConnectionOrigin) {
        self.route
            .with_value(|route| route.report_device_locked(origin.as_str()));
    }

    /// Prefixes a server-relative `path` with the origin of the box the app calls now.
    pub(crate) fn url(self, path: &str) -> String {
        format!("{}{path}", self.origin.get_untracked().as_str())
    }

    /// A client that calls the box at `origin` only, as checks of one box do, with the unlock
    /// this tab keeps.
    pub(crate) fn client_for(origin: &ConnectionOrigin) -> Result<MimuxClient, GatewayClientError> {
        let route = GatewayRoute::new(destination(origin, &GatewayMachine::default()));
        route.set_unlock(device_lock::kept_unlock::token().as_ref());
        route_client(&route)
    }

    /// The box at `origin` named as the app last learned it.
    pub(crate) fn known_machine(self, origin: &ConnectionOrigin) -> GatewayMachine {
        GatewayMachine::new(
            self.boxes
                .with_untracked(|boxes| boxes.get(origin).and_then(|known| known.machine.clone())),
        )
    }

    /// Moves every call to the box at `origin`, named `machine`, returning whether anything
    /// changed; the app refreshes what it shows after each move.
    pub(crate) fn move_to(self, origin: &ConnectionOrigin, machine: GatewayMachine) -> bool {
        let moved = self.origin.get_untracked() != *origin;
        let renamed = self.machine.get_untracked() != machine;
        if !moved && !renamed {
            return false;
        }
        self.route
            .with_value(|route| route.set(destination(origin, &machine)));
        self.origin.set(origin.clone());
        self.machine.set(machine);
        workspace_boxes::remember_last_gateway(origin);
        self.generation.update(|generation| *generation += 1);
        true
    }

    /// Sends calls with the credential the app keeps now, as after it obtained one.
    pub(crate) fn refresh_credential(self) {
        let origin = self.origin.get_untracked();
        let machine = self.machine.get_untracked();
        self.route
            .with_value(|route| route.set(destination(&origin, &machine)));
        self.credential_generation
            .update(|generation| *generation += 1);
    }

    /// Learns what the box at `origin` answered a check with, as [`box_lesson`] decides.
    pub(crate) fn learn_from_answer(
        self,
        origin: &ConnectionOrigin,
        lock: LockAnswer,
        machine: Option<&MachineName>,
        peers: &[WorkspaceGateway],
        relay: Option<&WakeRelay>,
    ) {
        match box_lesson(lock, machine) {
            BoxLesson::Workspace(machine) => self.learn_workspace(origin, machine, peers, relay),
            BoxLesson::WakeRelay => self.learn_locked_wake_relay(origin, relay),
            BoxLesson::Nothing => {}
        }
    }

    /// Learns the workspace the box at `origin` serves, and, when the app calls that box, its
    /// name and the wake relay it names.
    fn learn_workspace(
        self,
        origin: &ConnectionOrigin,
        machine: &MachineName,
        peers: &[WorkspaceGateway],
        relay: Option<&WakeRelay>,
    ) {
        self.update_boxes(|boxes| boxes.learn_workspace(origin, machine, peers));
        self.record_peers(origin, peers);
        if self.origin.get_untracked() == *origin {
            self.move_to(origin, GatewayMachine::new(Some(machine.clone())));
            self.learn_wake_relay(relay);
        }
    }

    /// Learns the wake relay the box at `origin` names while it holds this device locked, which
    /// teaches nothing else, when the app calls that box.
    fn learn_locked_wake_relay(self, origin: &ConnectionOrigin, relay: Option<&WakeRelay>) {
        if self.origin.get_untracked() == *origin {
            self.learn_wake_relay(relay);
        }
    }

    fn learn_wake_relay(self, relay: Option<&WakeRelay>) {
        let kept = kept_relay::load_wake_relay();
        let learned = kept_relay::learned_from_box(kept.as_ref(), relay);
        if learned != kept {
            kept_relay::save_wake_relay(learned.as_ref());
        }
        let address = learned.map(|relay| relay.address);
        if self
            .answers
            .with_untracked(|answers| answers.wake_relay != address)
        {
            self.answers.update(|answers| answers.wake_relay = address);
        }
    }

    fn record_peers(self, origin: &ConnectionOrigin, peers: &[WorkspaceGateway]) {
        let unchanged = self.answers.with_untracked(|answers| {
            answers
                .peers_by_box
                .iter()
                .any(|(known, listed)| known == origin && listed.as_slice() == peers)
        });
        if !unchanged {
            self.answers.update(|answers| {
                answers.peers_by_box.retain(|(known, _)| known != origin);
                answers.peers_by_box.push((origin.clone(), peers.to_vec()));
            });
        }
    }

    fn update_boxes(self, update: impl FnOnce(&mut WorkspaceBoxes)) {
        let mut boxes = self.boxes.get_untracked();
        update(&mut boxes);
        if self.boxes.with_untracked(|known| *known != boxes) {
            boxes.save();
            self.boxes.set(boxes);
        }
    }
}

/// What a box's answer to a check teaches about the workspace.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum BoxLesson<'a> {
    /// The workspace the box, named `machine`, serves, with its peers and wake relay.
    Workspace(&'a MachineName),
    /// Only the wake relay it names, since a box that holds the device locked shows nothing else.
    WakeRelay,
    /// Nothing, from a box that names no machine.
    Nothing,
}

/// What an answer that says `lock` from a box naming `machine` teaches.
const fn box_lesson(lock: LockAnswer, machine: Option<&MachineName>) -> BoxLesson<'_> {
    match (lock, machine) {
        (LockAnswer::Locked, _) => BoxLesson::WakeRelay,
        (_, Some(machine)) => BoxLesson::Workspace(machine),
        (_, None) => BoxLesson::Nothing,
    }
}

fn box_name(boxes: &WorkspaceBoxes, origin: &ConnectionOrigin) -> String {
    boxes.get(origin).map_or_else(
        || {
            WorkspaceBox {
                origin: origin.clone(),
                machine: None,
            }
            .name()
        },
        WorkspaceBox::name,
    )
}

fn destination(origin: &ConnectionOrigin, machine: &GatewayMachine) -> GatewayDestination {
    GatewayDestination::new(
        origin.as_str().to_owned(),
        device_credential::credential_for(origin).as_ref(),
        machine.name().cloned(),
    )
}

#[cfg_attr(
    target_arch = "wasm32",
    expect(
        clippy::unnecessary_wraps,
        reason = "only the native host channel can fail"
    )
)]
fn route_client(route: &GatewayRoute) -> Result<MimuxClient, GatewayClientError> {
    #[cfg(target_arch = "wasm32")]
    {
        Ok(MimuxClient::connect_gateway(route.clone()))
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        Ok(MimuxClient::connect_lazy(
            route.destination().endpoint().to_owned(),
        )?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_box_that_holds_the_device_locked_teaches_only_its_wake_relay() {
        let tower = MachineName::try_new("tower".to_owned()).unwrap();
        assert_eq!(
            box_lesson(LockAnswer::Locked, Some(&tower)),
            BoxLesson::WakeRelay
        );
        for lock in [
            LockAnswer::Unlocked,
            LockAnswer::NotRequired { cleared_at: None },
            LockAnswer::Unknown,
        ] {
            assert_eq!(
                box_lesson(lock, Some(&tower)),
                BoxLesson::Workspace(&tower),
                "{lock:?}"
            );
            assert_eq!(box_lesson(lock, None), BoxLesson::Nothing, "{lock:?}");
        }
    }
}
