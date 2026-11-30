//! Answers requests for a configured host's files and sessions through that host's own Mimux.

use std::time::Instant;

use mimux_application::terminal::remote_host_admission;
use mimux_infra::ssh::HostForwardError;
use mimux_models::{RemoteHost, RemoteHostSignOfLife};
use mimux_wire::{
    host_forward::{HostForwardMethod, decode_host_forward_reply},
    pb::ErrorReason,
};
use tonic::{Code, Status};

use crate::{
    grpc::{error_detail, logged_status, unavailable_hosts},
    state::AppState,
};

/// Relays `request` to `host`, whose server answers it as it answers its own clients, and returns
/// that answer. The caller clears the request's own host first, which names `host` only here. A
/// host the latest listing holds as not answering is refused before any connection, and one `ssh`
/// does not reach is recorded as not answering.
pub(super) async fn forward<Response: prost::Message + Default>(
    state: &AppState,
    host: &RemoteHost,
    method: HostForwardMethod,
    request: &impl prost::Message,
) -> Result<Response, Status> {
    let remote_hosts = &state.remote_hosts;
    remote_host_admission::admit(host, &remote_hosts.snapshot())
        .map_err(|error| unavailable_hosts::admission_refused(remote_hosts, error))?;
    let contact_started_at = Instant::now();
    let reply = match remote_hosts
        .client
        .forward_request(host, method.as_str(), &request.encode_to_vec())
        .await
    {
        Ok(reply) => reply,
        Err(HostForwardError::Unreachable(unreachable)) => {
            return Err(unavailable_hosts::unreachable(
                remote_hosts,
                host,
                contact_started_at,
                unreachable,
            )
            .await);
        }
        Err(HostForwardError::Unavailable(reason)) => return Err(Status::unavailable(reason)),
        Err(HostForwardError::Unsupported(reason)) => {
            return Err(Status::failed_precondition(reason));
        }
        Err(HostForwardError::Failed(error)) => {
            return Err(logged_status(
                "forwarding a request to a remote host failed",
                &format!("{error:#}"),
                Code::Internal,
                "remote host request failed",
                error_detail(ErrorReason::Unexpected),
            ));
        }
    };
    remote_hosts.observe_sign_of_life(host, RemoteHostSignOfLife::RemoteOperationSucceeded);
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
