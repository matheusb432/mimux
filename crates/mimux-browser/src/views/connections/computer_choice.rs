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
    check_computer_answer(origin).await.0
}

/// Checks `origin` as [`check_computer`] does, with the answer of a computer that answered.
async fn check_computer_answer(
    origin: &ConnectionOrigin,
) -> (
    ComputerProbe,
    Option<pb::GetConnectionAuthenticationResponse>,
) {
    let Some(client) = computers::client_for(origin).ok() else {
        return (ComputerProbe::Unreachable, None);
    };
    let mut connections = client.connections();
    let operation = connections
        .get_connection_authentication(request(pb::GetConnectionAuthenticationRequest {}));
    let timeout = gloo_timers::future::TimeoutFuture::new(COMPUTER_CHECK_TIMEOUT_MS);
    futures_util::pin_mut!(operation, timeout);
    let probe = match select(operation, timeout).await {
        Either::Left((Ok(response), _)) => {
            let response = response.into_inner();
            let probe = if response.authenticated {
                ComputerProbe::Paired
            } else {
                ComputerProbe::Unpaired
            };
            return (probe, Some(response));
        }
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
    };
    (probe, None)
}

/// The computer a choice settled on and what its check showed.
pub(super) struct ChosenComputer {
    pub(super) origin: ConnectionOrigin,
    pub(super) answered: bool,
    /// Its answer, which spares the authentication gate asking again.
    pub(super) authentication: Option<pb::GetConnectionAuthenticationResponse>,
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
            let (probe, answer) = check_computer_answer(&origin).await;
            (origin, probe, answer)
        })
        .collect::<FuturesUnordered<_>>();
    let mut answers = Vec::new();
    let mut grace = gloo_timers::future::TimeoutFuture::new(first_grace_ms).fuse();
    let mut first_grace_elapsed = false;
    loop {
        if let ComputerChoice::Use(origin) = candidates.choose(first_grace_elapsed) {
            return ChosenComputer {
                answered: candidates.probe(origin).answered(),
                authentication: answers
                    .into_iter()
                    .find_map(|(answered, answer)| (answered == *origin).then_some(answer)),
                origin: origin.clone(),
            };
        }
        let next_check = checks.next();
        futures_util::pin_mut!(next_check);
        match select(next_check, &mut grace).await {
            Either::Left((Some((origin, probe, answer)), _)) => {
                candidates.record(&origin, probe);
                if let Some(answer) = answer {
                    answers.push((origin, answer));
                }
            }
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
