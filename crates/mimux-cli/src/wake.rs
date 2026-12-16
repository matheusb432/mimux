//! `mimux wake` sends a wake packet through the running server or exports the phone's computer
//! list through the installed server executable.

use std::time::Duration;

use clap::Args;
use mimux_client::{MimuxClient, RpcError, request, streaming::StreamConnection};
use mimux_models::{
    REMOTE_HOST_WAKE_CHECK_INTERVAL, REMOTE_HOST_WAKE_WAIT_MAX, RemoteHost, RemoteHostSessions,
    RemoteHostTime, RemoteHostWakeProgress, connections::ConfiguredServerPort,
};
use mimux_wire::pb::{self, ErrorReason};
use tokio::time::{Instant, MissedTickBehavior};

use crate::{
    error::Error,
    output::{ExitCode, Outcome},
    process::CommandRunner,
    rpc,
};

#[derive(Debug, Args)]
pub(crate) struct Arguments {
    /// A configured host, as `remote.hosts` names it, whose wake target `remote.wake` gives.
    #[arg(required_unless_present = "qr", value_parser = crate::terminal::parse_remote_host)]
    host: Option<RemoteHost>,
    /// Wait up to three minutes for the host's Mimux to answer.
    #[arg(long)]
    wait: bool,
    /// Print a QR code with the configured computers for Mimux on Android.
    #[arg(long, conflicts_with_all = ["host", "wait"])]
    qr: bool,
}

fn phone_setup() -> Result<Outcome, Error> {
    let server = crate::lifecycle::installed_server()?;
    let output = CommandRunner::new(Duration::from_secs(40))
        .run(
            server,
            &["phone-computers".to_owned(), "--qr".to_owned()],
            &[],
        )
        .map_err(|error| Error::Unavailable(error.to_string()))?;
    if !output.status.success() {
        return Err(Error::Unavailable(output.diagnostic()));
    }
    Ok(Outcome {
        code: ExitCode::Success,
        stdout: output.stdout,
        stderr: output.stderr,
    })
}

pub(crate) async fn run(
    port: Option<ConfiguredServerPort>,
    arguments: Arguments,
) -> Result<Outcome, Error> {
    let Some(host) = arguments.host else {
        return phone_setup();
    };
    let port = crate::app::resolved_port(port)?;
    let client = rpc::connect(port).await?;
    let sent = client
        .terminal_sessions()
        .wake_remote_host(request(pb::WakeRemoteHostRequest {
            host: host.to_string(),
        }))
        .await
        .map_err(|status| wake_error(&host, &status))?
        .into_inner();
    let progress = RemoteHostWakeProgress::Sending.sent(time_now());
    let message = format!("sent a wake packet to {host} on {}", sent.interface);
    if !arguments.wait {
        return Ok(Outcome::success(message));
    }
    eprintln!(
        "{message}; waiting up to {} minutes for it to answer",
        REMOTE_HOST_WAKE_WAIT_MAX.as_secs() / 60
    );
    rpc::with_stream_connection(&client, port, async |connection| {
        wait_until_answering(&client, connection, &host, progress).await
    })
    .await?;
    Ok(Outcome::success(format!("{host} answers")))
}

/// Follows the server's listings of `host` under the shared wake `progress`, asking the server to
/// try the hosts every [`REMOTE_HOST_WAKE_CHECK_INTERVAL`], until the host answers or the wait
/// ends.
async fn wait_until_answering(
    client: &MimuxClient,
    connection: &StreamConnection,
    host: &RemoteHost,
    mut progress: RemoteHostWakeProgress,
) -> Result<(), Error> {
    let deadline = Instant::now() + REMOTE_HOST_WAKE_WAIT_MAX;
    let opened = tokio::time::timeout_at(
        deadline,
        connection.open(pb::stream_open::Request::RemoteHosts(
            pb::WatchRemoteHostsRequest::default(),
        )),
    )
    .await
    .map_err(|_| not_answering(host))?;
    let mut listings = opened.map_err(|error| rpc::stream_error(&error))?;
    let mut retries = tokio::time::interval_at(
        Instant::now() + REMOTE_HOST_WAKE_CHECK_INTERVAL,
        REMOTE_HOST_WAKE_CHECK_INTERVAL,
    );
    retries.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let mut listed = None::<RemoteHostSessions>;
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
                if let Some(host) = listed_host(&response, host) {
                    listed = Some(host);
                }
            }
        }
        progress = progress
            .follow(listed.as_ref(), time_now())
            .unwrap_or(progress);
        match progress {
            RemoteHostWakeProgress::Answered => return Ok(()),
            RemoteHostWakeProgress::TimedOut => return Err(not_answering(host)),
            _ => {}
        }
    }
}

/// `host` as `response` lists it, when it does.
fn listed_host(
    response: &pb::WatchRemoteHostsResponse,
    host: &RemoteHost,
) -> Option<RemoteHostSessions> {
    response
        .remote_hosts
        .iter()
        .filter_map(|listed| RemoteHostSessions::try_from(listed.clone()).ok())
        .find(|listed| &listed.host == host)
}

fn time_now() -> RemoteHostTime {
    RemoteHostTime::from_unix_millis(jiff::Timestamp::now().as_millisecond())
}

fn not_answering(host: &RemoteHost) -> Error {
    Error::Unavailable(format!(
        "{host} did not answer within {} minutes of its wake packet; check that its Ethernet \
         cable is plugged in and that it wakes on a magic packet",
        REMOTE_HOST_WAKE_WAIT_MAX.as_secs() / 60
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
    fn the_wait_reads_the_hosts_own_listing() {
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
        assert!(
            listed_host(&listing("desktop", running()), &host())
                .is_some_and(|listed| listed.host == host())
        );
        assert!(listed_host(&listing("server", running()), &host()).is_none());
    }
}
