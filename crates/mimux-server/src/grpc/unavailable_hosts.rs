//! Answers for work on a configured host the server holds as not answering, or whose `ssh` did
//! not reach it: each names the host and why, as far as the server can tell, and has the monitor
//! try the host again even while Tailscale holds it as gone, so a host that answers again is
//! listed as running within the requested spacing.

use std::time::Instant;

use mimux_application::{
    ports::RemoteHostUnreachable, terminal::remote_host_admission::RemoteHostAdmissionError,
};
use mimux_models::{RemoteHost, RemoteHostFailureKind, RemoteHostUnavailable};
use tonic::Status;

use crate::{
    grpc::{host_unavailable_status, invalid_argument},
    remote_hosts::RemoteHosts,
};

/// Refuses work on a host the latest listing holds as not answering.
pub(super) fn refused(remote_hosts: &RemoteHosts, unavailable: RemoteHostUnavailable) -> Status {
    tracing::debug!(
        host = %unavailable.host(),
        reason = unavailable.reason(),
        "refusing work on a host that is not answering"
    );
    remote_hosts.request_attempt();
    host_unavailable_status(unavailable)
}

/// Answers a host the admission refused: one not configured is an invalid argument.
pub(super) fn admission_refused(
    remote_hosts: &RemoteHosts,
    error: RemoteHostAdmissionError,
) -> Status {
    match error {
        RemoteHostAdmissionError::UnknownHost(_) => invalid_argument("host"),
        RemoteHostAdmissionError::HostUnavailable(unavailable) => {
            refused(remote_hosts, *unavailable)
        }
    }
}

/// Records that `ssh`, started at `contact_started_at`, did not reach `host`, failing as `failure`
/// with `error`, as a failed scan would, and has the monitor try the host again. Returns the host's
/// state the updated listing gives when the attempt failed before `ssh` logged in, so the host ran
/// nothing of it; `None` otherwise, as for a connection lost midway, which leaves what the host did
/// unknown.
pub(super) async fn record_unreachable(
    remote_hosts: &RemoteHosts,
    host: &RemoteHost,
    contact_started_at: Instant,
    failure: RemoteHostFailureKind,
    error: &anyhow::Error,
) -> Option<RemoteHostUnavailable> {
    tracing::warn!(%host, error = format!("{error:#}"), "remote host did not answer a request");
    let unavailable = remote_hosts
        .record_unreachable(host, contact_started_at, failure, error)
        .await;
    remote_hosts.request_attempt();
    unavailable.filter(|_| failure.before_login())
}

/// Answers a request `ssh`, started at `contact_started_at`, did not carry to `host` with the
/// host's state, recording it; a request that may have reached the host fails as unavailable
/// without one.
pub(super) async fn unreachable(
    remote_hosts: &RemoteHosts,
    host: &RemoteHost,
    contact_started_at: Instant,
    unreachable: RemoteHostUnreachable,
) -> Status {
    let failure = unreachable.failure;
    let error = anyhow::Error::new(unreachable);
    match record_unreachable(remote_hosts, host, contact_started_at, failure, &error).await {
        Some(unavailable) => host_unavailable_status(unavailable),
        None => Status::unavailable(error.to_string()),
    }
}
