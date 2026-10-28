//! Checks which paired computers answer and chooses one under the failover policy.

use futures_util::{
    FutureExt as _, StreamExt as _,
    future::{Either, select},
    stream::FuturesUnordered,
};
use mimux_client::request;
use mimux_models::connections::ConnectionOrigin;
use mimux_wire::pb::{self, ErrorReason};

use super::{
    computer_failover::{
        COMPUTER_CHECK_TIMEOUT_MS, ComputerCandidates, ComputerChoice, ComputerProbe,
    },
    computers,
};
use crate::shared::grpc::RequestError;

/// Asks `origin` whether it recognizes this app, within the check deadline.
pub(super) async fn check_computer(origin: &ConnectionOrigin) -> ComputerProbe {
    let Some(client) = computers::client_for(origin).ok() else {
        return ComputerProbe::Unreachable;
    };
    let mut connections = client.connections();
    let operation = connections
        .get_connection_authentication(request(pb::GetConnectionAuthenticationRequest {}));
    let timeout = gloo_timers::future::TimeoutFuture::new(COMPUTER_CHECK_TIMEOUT_MS);
    futures_util::pin_mut!(operation, timeout);
    match select(operation, timeout).await {
        Either::Left((Ok(response), _)) if response.get_ref().authenticated => {
            ComputerProbe::Paired
        }
        Either::Left((Ok(_), _)) => ComputerProbe::Unpaired,
        Either::Left((Err(status), _)) => {
            let error = RequestError::from(status);
            if error == RequestError::Unauthenticated
                || error.has_api_reason(ErrorReason::PairingInvalid)
            {
                ComputerProbe::Unpaired
            } else {
                ComputerProbe::Unreachable
            }
        }
        Either::Right(_) => ComputerProbe::Unreachable,
    }
}

/// The computer a choice settled on and what its check showed.
pub(super) struct ChosenComputer {
    pub(super) origin: ConnectionOrigin,
    pub(super) answered: bool,
}

/// Checks every candidate without a recorded result at once and chooses as soon as the policy
/// allows. `first_grace_ms` bounds how long the first candidate keeps priority, and `on_grace`
/// runs when it ends before a choice.
pub(super) async fn choose_answering_computer(
    mut candidates: ComputerCandidates,
    first_grace_ms: u32,
    mut on_grace: impl FnMut(),
) -> ChosenComputer {
    let mut checks = candidates
        .unchecked()
        .cloned()
        .map(|origin| async move {
            let probe = check_computer(&origin).await;
            (origin, probe)
        })
        .collect::<FuturesUnordered<_>>();
    let mut grace = gloo_timers::future::TimeoutFuture::new(first_grace_ms).fuse();
    let mut first_grace_elapsed = false;
    loop {
        if let ComputerChoice::Use(origin) = candidates.choose(first_grace_elapsed) {
            return ChosenComputer {
                answered: candidates.probe(origin).answered(),
                origin: origin.clone(),
            };
        }
        let next_check = checks.next();
        futures_util::pin_mut!(next_check);
        match select(next_check, &mut grace).await {
            Either::Left((Some((origin, probe)), _)) => candidates.record(&origin, probe),
            Either::Left((None, _)) => {
                candidates.give_up_pending();
            }
            Either::Right(((), _)) => {
                first_grace_elapsed = true;
                on_grace();
            }
        }
    }
}
