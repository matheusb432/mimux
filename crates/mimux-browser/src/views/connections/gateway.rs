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
    connections::{ConnectionOrigin, WorkspaceGateway, wake_relay::WakeRelayAddress},
};

use super::{
    device_credential, wake_relay,
    workspace_boxes::{self, WorkspaceBox, WorkspaceBoxes},
};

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
    /// The wake relay the box the app calls named in its last authentication answer, kept from
    /// an earlier launch until it answers.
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
                wake_relay: wake_relay::load_wake_relay(),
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

    /// Whether the box the app calls recognizes it only by a bearer credential, which media
    /// elements and other plain URL loads cannot send; the page's box also holds its cookie.
    pub(crate) fn uses_bearer_credential(self) -> bool {
        !self.is_page_box()
    }

    /// Prefixes a server-relative `path` with the origin of the box the app calls now.
    pub(crate) fn url(self, path: &str) -> String {
        format!("{}{path}", self.origin.get_untracked().as_str())
    }

    /// A client that calls the box at `origin` only, as checks of one box do.
    pub(crate) fn client_for(origin: &ConnectionOrigin) -> Result<MimuxClient, GatewayClientError> {
        route_client(&GatewayRoute::new(destination(
            origin,
            &GatewayMachine::default(),
        )))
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

    /// Learns the workspace the box at `origin` serves, and, when the app calls that box, its
    /// name and the wake relay it names.
    pub(crate) fn learn_workspace(
        self,
        origin: &ConnectionOrigin,
        machine: &MachineName,
        peers: &[WorkspaceGateway],
        relay: Option<&WakeRelayAddress>,
    ) {
        self.update_boxes(|boxes| boxes.learn_workspace(origin, machine, peers));
        self.record_peers(origin, peers);
        if self.origin.get_untracked() == *origin {
            self.move_to(origin, GatewayMachine::new(Some(machine.clone())));
            if self
                .answers
                .with_untracked(|answers| answers.wake_relay.as_ref() != relay)
            {
                wake_relay::save_wake_relay(relay);
                self.answers
                    .update(|answers| answers.wake_relay = relay.cloned());
            }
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
