//! Answers requests for a configured host's files and sessions through that host's own Mimux.

use mimux_infra::ssh::HostForwardError;
use mimux_models::{RemoteHost, RemoteHostSignOfLife};
use mimux_wire::{
    host_forward::{HostForwardMethod, decode_host_forward_reply},
    pb::ErrorReason,
};
use tonic::{Code, Status};

use crate::{
    grpc::{error_detail, invalid_argument, logged_status},
    state::AppState,
};

/// Relays `request` to `host`, whose server answers it as it answers its own clients, and returns
/// that answer. The caller clears the request's own host first, which names `host` only here.
pub(super) async fn forward<Response: prost::Message + Default>(
    state: &AppState,
    host: &RemoteHost,
    method: HostForwardMethod,
    request: &impl prost::Message,
) -> Result<Response, Status> {
    if !state.remote_hosts.configured().contains(host) {
        return Err(invalid_argument("host"));
    }
    let reply = state
        .remote_hosts
        .client
        .forward_request(host, method.as_str(), &request.encode_to_vec())
        .await
        .map_err(|error| match error {
            HostForwardError::Unavailable(reason) => Status::unavailable(reason),
            HostForwardError::Unsupported(reason) => Status::failed_precondition(reason),
            HostForwardError::Failed(error) => logged_status(
                "forwarding a request to a remote host failed",
                &format!("{error:#}"),
                Code::Internal,
                "remote host request failed",
                error_detail(ErrorReason::Unexpected),
            ),
        })?;
    state
        .remote_hosts
        .observe_sign_of_life(host, RemoteHostSignOfLife::RemoteOperationSucceeded);
    decode_host_forward_reply(&reply).map_err(|error| {
        logged_status(
            "decoding a remote host's reply failed",
            &error,
            Code::Internal,
            "remote host request failed",
            error_detail(ErrorReason::Unexpected),
        )
    })?
}
