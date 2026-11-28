//! A configured host the server holds as not answering that shows a sign of life: a request its
//! Mimux answered, or Tailscale reporting its machine back, has the server try it at once and
//! start its backoff again, instead of waiting out the longest wait between attempts.

use std::time::{Duration, Instant};

use mimux_wire::pb::{self, terminal_session_service_client::TerminalSessionServiceClient};
use prost::Message as _;

use super::{RemoteFixture, remote_fixture, remote_fixture_with_tailnet};
use crate::support;

/// Follows the server's host listings as a client does, which keeps `notebook` scanned without
/// asking for listings as session lists do.
async fn follow_hosts(fixture: &RemoteFixture) -> support::streaming::ClientStream {
    support::open_stream(
        fixture.server.port(),
        pb::stream_open::Request::RemoteHosts(pb::WatchRemoteHostsRequest {
            held_fingerprint: None,
        }),
    )
    .await
}

/// Waits up to `wait_max` for a listing of `notebook` that `accepts`.
async fn notebook_where(
    hosts: &mut support::streaming::ClientStream,
    wait_max: Duration,
    accepts: impl Fn(&pb::RemoteHostSessions) -> bool,
) -> Option<pb::RemoteHostSessions> {
    tokio::time::timeout(wait_max, async {
        loop {
            let response = hosts
                .message::<pb::WatchRemoteHostsResponse>()
                .await
                .unwrap()
                .unwrap();
            let host = response.remote_hosts.into_iter().next().unwrap();
            if accepts(&host) {
                return host;
            }
        }
    })
    .await
    .ok()
}

fn unreachable(host: &pb::RemoteHostSessions) -> bool {
    matches!(
        host.listing,
        Some(pb::remote_host_sessions::Listing::Unreachable(_))
    )
}

fn running(host: &pb::RemoteHostSessions) -> bool {
    matches!(
        host.listing,
        Some(pb::remote_host_sessions::Listing::Running(_))
    )
}

fn scan_count(fixture: &RemoteFixture) -> usize {
    std::fs::read_to_string(fixture.sessions.with_extension("scans"))
        .unwrap_or_default()
        .lines()
        .count()
}

async fn refresh(fixture: &RemoteFixture) {
    TerminalSessionServiceClient::new(fixture.channel.clone())
        .refresh_remote_hosts(pb::RefreshRemoteHostsRequest {})
        .await
        .unwrap();
}

/// Waits up to `wait_max` for the fixture's host to be scanned more than `count` times, returning
/// when it was.
async fn scanned_after(
    fixture: &RemoteFixture,
    count: usize,
    wait_max: Duration,
) -> Option<Instant> {
    tokio::time::timeout(wait_max, async {
        while scan_count(fixture) <= count {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        Instant::now()
    })
    .await
    .ok()
}

#[tokio::test]
async fn a_host_that_answers_a_forwarded_request_is_listed_again_without_waiting_out_its_backoff() {
    let fixture = remote_fixture(&["alpha"]).await;
    fixture.wait_for_listing(&["alpha"]).await;
    let mut hosts = follow_hosts(&fixture).await;
    std::fs::write(
        fixture.sessions.with_extension("offline"),
        "ssh: connect to host notebook port 22: Connection timed out
",
    )
    .unwrap();
    refresh(&fixture).await;
    assert!(
        notebook_where(&mut hosts, Duration::from_secs(10), unreachable)
            .await
            .is_some(),
        "the server never held notebook as not answering"
    );

    // The failed scan holds the next one back by the 15 s backoff.
    std::fs::remove_file(fixture.sessions.with_extension("offline")).unwrap();
    let tools = fixture.sessions.parent().unwrap();
    let file = pb::ReadFileResponse {
        content_type: "text/plain".to_owned(),
        data: b"notes".to_vec(),
        ..pb::ReadFileResponse::default()
    };
    std::fs::write(
        tools.join("reply-read-file"),
        mimux_wire::host_forward::encode_host_forward_reply(Ok(file.encode_to_vec())),
    )
    .unwrap();
    let answered = Instant::now();
    pb::file_service_client::FileServiceClient::new(fixture.channel.clone())
        .read_file(pb::ReadFileRequest {
            path: "/srv/notes.txt".to_owned(),
            host: Some("notebook".to_owned()),
            preview: None,
            version_known: None,
        })
        .await
        .unwrap();
    let listed = notebook_where(&mut hosts, Duration::from_secs(8), running).await;
    assert!(
        listed.is_some(),
        "notebook answered a forwarded request but stayed held as not answering for {:?}",
        answered.elapsed()
    );
}

#[tokio::test]
async fn a_machine_tailscale_reports_back_is_tried_at_once_and_again_soon_while_still_silent() {
    // A thirtieth of the real waits: listings every 0.5 s backing off to 4 s, Tailscale polled
    // every 0.5 s.
    let timers = support::RemoteHostTimerDivisor(30);
    let online = super::unavailable::tailnet_status(true, "0001-01-01T00:00:00Z", "");
    let fixture = remote_fixture_with_tailnet(&["alpha"], false, timers, Some(&online)).await;
    fixture.wait_for_listing(&["alpha"]).await;
    let mut hosts = follow_hosts(&fixture).await;
    std::fs::write(
        fixture.sessions.with_extension("offline"),
        "ssh: connect to host notebook port 22: Connection timed out
",
    )
    .unwrap();
    notebook_where(&mut hosts, Duration::from_secs(10), unreachable)
        .await
        .unwrap();
    // Failing scans back off to the longest wait, then Tailscale holds the machine as gone.
    let backoff_max = timers.divide(Duration::from_mins(2));
    tokio::time::sleep(backoff_max * 2).await;
    super::unavailable::report_tailnet_peer(&fixture, false, &jiff::Timestamp::now().to_string());
    notebook_where(&mut hosts, Duration::from_secs(10), |host| {
        host.unavailability.as_ref().is_some_and(|unavailability| {
            unavailability.cause() == pb::RemoteHostUnavailableCause::AsleepOrOff
        })
    })
    .await
    .unwrap();

    // Tailscale reports the machine back before its ssh answers, as a stale report would.
    let scans = scan_count(&fixture);
    let reported = Instant::now();
    super::unavailable::report_tailnet_peer(&fixture, true, "0001-01-01T00:00:00Z");
    let first = scanned_after(&fixture, scans, backoff_max).await;
    assert!(
        first.is_some(),
        "Tailscale reported notebook back and it was not tried within {backoff_max:?}"
    );
    let first = first.unwrap();
    let second = scanned_after(&fixture, scans + 1, backoff_max * 2)
        .await
        .unwrap();
    assert!(
        second.duration_since(first) < backoff_max / 2,
        "after a sign of life the next attempt waited {:?}, near the longest wait {backoff_max:?}",
        second.duration_since(first)
    );
    println!(
        "tried {:?} after Tailscale reported notebook back, then again {:?} later",
        first.duration_since(reported),
        second.duration_since(first)
    );

    std::fs::remove_file(fixture.sessions.with_extension("offline")).unwrap();
    assert!(
        notebook_where(&mut hosts, Duration::from_secs(10), running)
            .await
            .is_some()
    );
}
