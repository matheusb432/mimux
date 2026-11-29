//! Checks which boxes answer and recognize this app, and chooses one under the gateway policy.

use futures_util::{
    FutureExt as _, StreamExt as _,
    future::{Either, select},
    stream::FuturesUnordered,
};
use mimux_client::MimuxClient;
use mimux_models::{
    MachineName,
    connections::{
        ConnectionAuthenticationAccess, ConnectionOrigin, PairedDeviceId, WorkspaceGateway,
        wake_relay::WakeRelayAddress,
    },
};
use mimux_wire::pb::ErrorReason;

use super::{
    gateway::Gateway,
    gateway_choice::{BOX_CHECK_TIMEOUT_MS, BoxProbe, GatewayCandidates, GatewayChoice},
};
use crate::shared::grpc::RequestError;

/// What a box that answered said about this app and its workspace.
#[derive(Clone, Debug)]
pub(crate) struct BoxAnswer {
    pub(crate) paired: bool,
    pub(crate) device: Option<PairedDeviceId>,
    pub(crate) machine: Option<MachineName>,
    pub(crate) peers: Vec<WorkspaceGateway>,
    pub(crate) wake_relay: Option<WakeRelayAddress>,
    /// The box's wire contract, empty from boxes that predate reporting it.
    pub(crate) wire_contract: String,
}

/// One box's check, with its answer when it gave one.
#[derive(Clone, Debug)]
pub(crate) struct BoxCheck {
    pub(crate) probe: BoxProbe,
    pub(crate) answer: Option<BoxAnswer>,
}

/// Asks the box `client` calls whether it recognizes this app, within the check deadline.
pub(crate) async fn check_box(client: &MimuxClient) -> BoxCheck {
    let operation = client.connection_authentication();
    let timeout = gloo_timers::future::TimeoutFuture::new(BOX_CHECK_TIMEOUT_MS);
    futures_util::pin_mut!(operation, timeout);
    match select(operation, timeout).await {
        Either::Left((Ok(authentication), _)) => {
            let wire_contract = authentication.wire_contract.unwrap_or_default();
            let answer = match authentication.access {
                ConnectionAuthenticationAccess::Authenticated {
                    device,
                    machine,
                    workspace_peers,
                    wake_relay,
                    ..
                } => BoxAnswer {
                    paired: true,
                    device,
                    machine,
                    peers: workspace_peers,
                    wake_relay,
                    wire_contract,
                },
                ConnectionAuthenticationAccess::Unauthenticated => BoxAnswer {
                    paired: false,
                    device: None,
                    machine: None,
                    peers: Vec::new(),
                    wake_relay: None,
                    wire_contract,
                },
            };
            BoxCheck {
                probe: if answer.paired {
                    BoxProbe::Paired
                } else {
                    BoxProbe::Unpaired
                },
                answer: Some(answer),
            }
        }
        Either::Left((Err(error), _)) => {
            let error = RequestError::from(error);
            let probe = if error == RequestError::Unauthenticated
                || error.has_api_reason(ErrorReason::PairingInvalid)
            {
                BoxProbe::Unpaired
            } else {
                BoxProbe::Unreachable
            };
            BoxCheck {
                probe,
                answer: None,
            }
        }
        Either::Right(_) => BoxCheck {
            probe: BoxProbe::Unreachable,
            answer: None,
        },
    }
}

/// Checks the box at `origin` as [`check_box`] does.
pub(crate) async fn check_box_at(origin: &ConnectionOrigin) -> BoxCheck {
    match Gateway::client_for(origin) {
        Ok(client) => check_box(&client).await,
        Err(_) => BoxCheck {
            probe: BoxProbe::Unreachable,
            answer: None,
        },
    }
}

/// The box a choice settled on and the check that settled it.
pub(crate) struct ChosenBox {
    pub(crate) origin: ConnectionOrigin,
    pub(crate) check: Option<BoxCheck>,
}

/// Checks every candidate without a recorded result at once, reports each check to `on_check`,
/// and chooses as soon as the policy allows. `first_grace_ms` bounds how long the first candidate
/// keeps priority.
pub(crate) async fn choose_answering_box(
    mut candidates: GatewayCandidates,
    first_grace_ms: u32,
    mut on_check: impl FnMut(&ConnectionOrigin, &BoxCheck),
) -> ChosenBox {
    let mut checks = candidates
        .unchecked()
        .cloned()
        .map(|origin| async move {
            let check = check_box_at(&origin).await;
            (origin, check)
        })
        .collect::<FuturesUnordered<_>>();
    let mut settled = Vec::<(ConnectionOrigin, BoxCheck)>::new();
    let mut grace = gloo_timers::future::TimeoutFuture::new(first_grace_ms).fuse();
    let mut first_grace_elapsed = false;
    loop {
        if let GatewayChoice::Use(origin) = candidates.choose(first_grace_elapsed) {
            let check = settled
                .iter()
                .find(|(checked, _)| checked == origin)
                .map(|(_, check)| check.clone());
            return ChosenBox {
                origin: origin.clone(),
                check,
            };
        }
        let next_check = checks.next();
        futures_util::pin_mut!(next_check);
        match select(next_check, &mut grace).await {
            Either::Left((Some((origin, check)), _)) => {
                on_check(&origin, &check);
                candidates.record(&origin, check.probe);
                settled.push((origin, check));
            }
            Either::Left((None, _)) => {
                candidates.give_up_pending();
            }
            Either::Right(((), _)) => {
                first_grace_elapsed = true;
            }
        }
    }
}
