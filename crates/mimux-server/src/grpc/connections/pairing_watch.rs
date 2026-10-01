use std::{pin::Pin, time::Duration};

use futures_util::{Stream, stream};
use mimux_application::connections::get_pairing::{self, GetPairing};
use mimux_infra::connections::pairing_credential_hash;
use mimux_models::connections::{PairingCredential, PairingState};
use mimux_wire::pb;
use tonic::Status;

use crate::connections::ConnectionSecurity;

pub(crate) type PairingStream =
    Pin<Box<dyn Stream<Item = Result<pb::WatchPairingResponse, Status>> + Send>>;

struct WatchState {
    security: ConnectionSecurity,
    changes: tokio::sync::watch::Receiver<()>,
    credential_hash: [u8; 32],
    wait_until: Option<tokio::time::Instant>,
    lifetime_end: tokio::time::Instant,
    finished: bool,
    _permit: tokio::sync::OwnedSemaphorePermit,
}

pub(crate) fn watch(
    security: &ConnectionSecurity,
    request: pb::WatchPairingRequest,
) -> Result<PairingStream, Status> {
    let credential = PairingCredential::parse(request.credential)
        .map_err(|_| Status::invalid_argument("The pairing code is invalid."))?;
    let permit = security
        .pairing_watchers
        .clone()
        .try_acquire_owned()
        .map_err(|_| Status::resource_exhausted("Too many pairing watchers are open."))?;
    let state = WatchState {
        security: security.clone(),
        changes: security.pairing_changes.subscribe(),
        credential_hash: pairing_credential_hash(&credential),
        wait_until: None,
        lifetime_end: tokio::time::Instant::now() + Duration::from_mins(15),
        finished: false,
        _permit: permit,
    };
    let updates = stream::unfold(state, |mut state| async move {
        if state.finished {
            return None;
        }
        if let Some(deadline) = state.wait_until {
            tokio::select! {
                result = state.changes.changed() => { if result.is_err() { return None; } },
                () = tokio::time::sleep_until(deadline.min(state.lifetime_end)) => {},
            }
        }
        if tokio::time::Instant::now() >= state.lifetime_end {
            state.finished = true;
            return Some((
                Err(Status::deadline_exceeded("The pairing watch expired.")),
                state,
            ));
        }
        let now = match super::now_seconds() {
            Ok(now) => now,
            Err(error) => {
                state.finished = true;
                return Some((Err(error), state));
            }
        };
        let result = get_pairing::execute(
            GetPairing {
                credential_hash: state.credential_hash,
                now_seconds: now,
            },
            &state.security.database,
        )
        .await;
        let update = match result {
            Ok(pairing) => {
                if let PairingState::Pending {
                    expires_at_unix_seconds,
                } = pairing
                {
                    let remaining = u64::try_from(expires_at_unix_seconds.saturating_sub(now))
                        .unwrap_or(0)
                        .min(900);
                    state.wait_until =
                        Some(tokio::time::Instant::now() + Duration::from_secs(remaining));
                } else {
                    state.finished = true;
                }
                Ok(pb::WatchPairingResponse {
                    status: Some(pairing.into()),
                })
            }
            Err(error) => {
                state.finished = true;
                Err(super::connection_status(&error))
            }
        };
        Some((update, state))
    });
    Ok(Box::pin(updates))
}
