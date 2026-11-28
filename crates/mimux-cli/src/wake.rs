//! `mimux wake <host> [--wait]`: has this machine's server send a configured host's Wake-on-LAN
//! packet, and with `--wait`, follows the server's listing of the host until it answers.

use std::time::Duration;

use clap::Args;
use mimux_client::{MimuxClient, RpcError, request, streaming::StreamConnection};
use mimux_models::{
    RemoteHost, RemoteHostListing, RemoteHostSessions, connections::ConfiguredServerPort,
};
use mimux_wire::pb::{self, ErrorReason};
use tokio::time::{Instant, MissedTickBehavior};

use crate::{error::Error, output::Outcome, rpc};

/// Covers a box starting from power-off, which takes about a minute, as well as one resuming from
/// sleep, which answers within seconds.
const WAKE_WAIT_MAX: Duration = Duration::from_mins(3);
/// How often the wait asks the server to try the hosts again, so the host is listed soon after it
/// answers rather than at the end of the server's backoff.
const HOST_RETRY_INTERVAL: Duration = Duration::from_secs(5);

#[derive(Debug, Args)]
pub(crate) struct Arguments {
    /// A configured host, as `remote.hosts` names it, whose wake target `remote.wake` gives.
    #[arg(value_parser = crate::terminal::parse_remote_host)]
    host: RemoteHost,
    /// Wait up to three minutes for the host's Mimux to answer.
    #[arg(long)]
    wait: bool,
}

pub(crate) async fn run(
    port: ConfiguredServerPort,
    arguments: Arguments,
) -> Result<Outcome, Error> {
    let Arguments { host, wait } = arguments;
    let client = rpc::connect(port).await?;
    let sent = client
        .terminal_sessions()
        .wake_remote_host(request(pb::WakeRemoteHostRequest {
            host: host.to_string(),
        }))
        .await
        .map_err(|status| wake_error(&host, &status))?
        .into_inner();
    let message = format!("sent a wake packet to {host} on {}", sent.interface);
    if !wait {
        return Ok(Outcome::success(message));
    }
    eprintln!(
        "{message}; waiting up to {} minutes for it to answer",
        WAKE_WAIT_MAX.as_secs() / 60
    );
    rpc::with_stream_connection(&client, port, async |connection| {
        wait_until_answering(&client, connection, &host).await
    })
    .await?;
    Ok(Outcome::success(format!("{host} answers")))
}

/// Follows the server's listings until `host` answers, asking the server to try the hosts every
/// [`HOST_RETRY_INTERVAL`], for up to [`WAKE_WAIT_MAX`].
async fn wait_until_answering(
    client: &MimuxClient,
    connection: &StreamConnection,
    host: &RemoteHost,
) -> Result<(), Error> {
    let deadline = Instant::now() + WAKE_WAIT_MAX;
    let opened = tokio::time::timeout_at(
        deadline,
        connection.open(pb::stream_open::Request::RemoteHosts(
            pb::WatchRemoteHostsRequest::default(),
        )),
    )
    .await
    .map_err(|_| not_answering(host))?;
    let mut listings = opened.map_err(|error| rpc::stream_error(&error))?;
    let mut retries =
        tokio::time::interval_at(Instant::now() + HOST_RETRY_INTERVAL, HOST_RETRY_INTERVAL);
    retries.set_missed_tick_behavior(MissedTickBehavior::Delay);
    loop {
        tokio::select! {
            () = tokio::time::sleep_until(deadline) => return Err(not_answering(host)),
            _ = retries.tick() => {
                client
                    .terminal_sessions()
                    .refresh_remote_hosts(request(pb::RefreshRemoteHostsRequest {}))
                    .await
                    .map_err(|status| rpc::error(&status))?;
            }
            message = listings.message::<pb::WatchRemoteHostsResponse>() => {
                let response = message
                    .map_err(|error| rpc::stream_error(&error))?
                    .ok_or_else(|| Error::Unavailable("the server ended its host listings".to_owned()))?;
                if answers(&response, host) {
                    return Ok(());
                }
            }
        }
    }
}

/// Whether `response` lists `host` as answering.
fn answers(response: &pb::WatchRemoteHostsResponse, host: &RemoteHost) -> bool {
    response
        .remote_hosts
        .iter()
        .filter_map(|listed| RemoteHostSessions::try_from(listed.clone()).ok())
        .any(|listed| {
            &listed.host == host && matches!(listed.listing, RemoteHostListing::Running(_))
        })
}

fn not_answering(host: &RemoteHost) -> Error {
    Error::Unavailable(format!(
        "{host} did not answer within {} minutes of its wake packet; check that its Ethernet \
         cable is plugged in and that it wakes on a magic packet",
        WAKE_WAIT_MAX.as_secs() / 60
    ))
}

/// Says why the server did not send `host`'s wake packet, and what the user can do instead.
fn wake_error(host: &RemoteHost, status: &tonic::Status) -> Error {
    match RpcError::from_status(status).reason() {
        Some(ErrorReason::WakeUnconfigured) => Error::Unavailable(format!(
            "this machine has no wake target for {host}; give it one under `[remote]` in this \
             machine's config.toml, such as \
             `wake = {{ {host} = {{ mac = \"00:11:22:33:44:55\", home_gateway_mac = \"66:77:88:99:aa:bb\" }} }}`"
        )),
        Some(ErrorReason::WakeOtherNetwork) => Error::Unavailable(format!(
            "this machine is not on {host}'s home network, so its wake packet would not reach \
             {host}; wake it from a computer on that network, or press its power button"
        )),
        Some(ErrorReason::WakeNetworkUnknown) => Error::Unavailable(format!(
            "this machine cannot tell which network it is on, so it did not send {host}'s wake \
             packet"
        )),
        None if status.code() == tonic::Code::InvalidArgument => Error::InvalidInvocation(format!(
            "{host} is not a configured host; list it in `hosts` under `[remote]` in this \
             machine's config.toml"
        )),
        _ => rpc::error(status),
    }
}

#[cfg(test)]
mod tests {
    use mimux_wire::pb::ErrorDetail;
    use prost::Message as _;
    use tonic::{Code, Status};

    use super::*;

    fn host() -> RemoteHost {
        RemoteHost::try_new("desktop".to_owned()).unwrap()
    }

    fn refused(reason: ErrorReason) -> Status {
        let detail = ErrorDetail {
            reason: reason.into(),
            ..ErrorDetail::default()
        };
        Status::with_details(
            Code::FailedPrecondition,
            "diagnostic text",
            detail.encode_to_vec().into(),
        )
    }

    #[test]
    fn each_refusal_says_why_and_what_to_do_instead() {
        for (reason, says) in [
            (ErrorReason::WakeUnconfigured, "no wake target for desktop"),
            (
                ErrorReason::WakeOtherNetwork,
                "not on desktop's home network",
            ),
            (
                ErrorReason::WakeNetworkUnknown,
                "cannot tell which network it is on",
            ),
        ] {
            let error = wake_error(&host(), &refused(reason));
            assert!(matches!(error, Error::Unavailable(_)), "{reason:?}");
            assert!(error.to_string().contains(says), "{reason:?}: {error}");
        }
        let unknown = wake_error(
            &host(),
            &Status::invalid_argument("request field is invalid"),
        );
        assert!(matches!(unknown, Error::InvalidInvocation(_)));
        assert!(
            unknown
                .to_string()
                .contains("desktop is not a configured host"),
            "{unknown}"
        );
    }

    #[test]
    fn the_wait_ends_once_the_host_is_listed_answering() {
        let listing = |host: &str, listing| pb::WatchRemoteHostsResponse {
            remote_hosts: vec![pb::RemoteHostSessions {
                host: host.to_owned(),
                listing,
                ..pb::RemoteHostSessions::default()
            }],
            unchanged: false,
        };
        let running = || {
            Some(pb::remote_host_sessions::Listing::Running(
                pb::RemoteSessionNames::default(),
            ))
        };
        assert!(answers(&listing("desktop", running()), &host()));
        assert!(!answers(&listing("server", running()), &host()));
        assert!(!answers(&listing("desktop", None), &host()));
        assert!(!answers(
            &listing(
                "desktop",
                Some(pb::remote_host_sessions::Listing::Unreachable(
                    "asleep".to_owned()
                ))
            ),
            &host()
        ));
    }
}
