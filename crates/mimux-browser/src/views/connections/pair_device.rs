use mimux_client::{MimuxClient, request};
use mimux_models::connections::{ConnectionCredential, ConnectionLabel, PairingCredential};
use mimux_wire::pb;

use crate::shared::grpc::RequestError;

const PAIRING_TIMEOUT_MS: u32 = 8_000;
/// Bounds a pairing nobody waits for, far past the slowest answer: a call given up earlier can
/// still pair on the box, which leaves it a device whose credential no app holds.
const UNATTENDED_PAIRING_TIMEOUT_MS: u32 = 120_000;

/// Pairs with `client`'s box and returns the device credential the app sends every box as a
/// bearer credential; a box that served the page also sets it as its cookie.
pub(super) async fn execute_for_credential(
    client: &MimuxClient,
    credential: PairingCredential,
    label: ConnectionLabel,
) -> Result<ConnectionCredential, RequestError> {
    pair_within(client, credential, label, PAIRING_TIMEOUT_MS).await
}

/// Pairs as [`execute_for_credential`] does, without giving up on a slow answer.
pub(super) async fn execute_unattended(
    client: &MimuxClient,
    credential: PairingCredential,
    label: ConnectionLabel,
) -> Result<ConnectionCredential, RequestError> {
    pair_within(client, credential, label, UNATTENDED_PAIRING_TIMEOUT_MS).await
}

async fn pair_within(
    client: &MimuxClient,
    credential: PairingCredential,
    label: ConnectionLabel,
    timeout_ms: u32,
) -> Result<ConnectionCredential, RequestError> {
    let response = send(client, credential, label, timeout_ms).await?;
    ConnectionCredential::parse(response.device_credential)
        .map_err(|_| RequestError::invalid_response())
}

async fn send(
    client: &MimuxClient,
    credential: PairingCredential,
    label: ConnectionLabel,
    timeout_ms: u32,
) -> Result<pb::PairDeviceResponse, RequestError> {
    let mut connections = client.connections();
    let operation = connections.pair_device(request(pb::PairDeviceRequest {
        credential: credential.expose().to_owned(),
        label: label.as_str().to_owned(),
        credential_in_response: true,
    }));
    let timeout = gloo_timers::future::TimeoutFuture::new(timeout_ms);
    futures_util::pin_mut!(operation, timeout);
    match futures_util::future::select(operation, timeout).await {
        futures_util::future::Either::Left((result, _)) => result
            .map(tonic::Response::into_inner)
            .map_err(RequestError::from),
        futures_util::future::Either::Right(_) => Err(RequestError::Timeout),
    }
}
