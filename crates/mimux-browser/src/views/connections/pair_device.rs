use mimux_client::{MimuxClient, request};
use mimux_models::connections::{ConnectionLabel, PairingCredential};
use mimux_wire::pb;

use crate::shared::grpc::RequestError;

pub(super) async fn execute(
    client: &MimuxClient,
    credential: PairingCredential,
    label: ConnectionLabel,
) -> Result<(), RequestError> {
    let mut connections = client.connections();
    let operation = connections.pair_device(request(pb::PairDeviceRequest {
        credential: credential.expose().to_owned(),
        label: label.as_str().to_owned(),
    }));
    let timeout = gloo_timers::future::TimeoutFuture::new(8_000);
    futures_util::pin_mut!(operation, timeout);
    match futures_util::future::select(operation, timeout).await {
        futures_util::future::Either::Left((result, _)) => {
            result.map(|_| ()).map_err(RequestError::from)
        }
        futures_util::future::Either::Right(_) => Err(RequestError::Timeout),
    }
}
