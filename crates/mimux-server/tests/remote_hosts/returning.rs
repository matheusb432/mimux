//! A configured host the server holds as not answering that shows a sign of life, such as
//! Tailscale reporting its machine back, or that a refused request asks to try, has the server try
//! it at once and start its backoff again, instead of waiting out the longest wait between
//! attempts. A host the attempt a refused request asks for finds answering stays listed as
//! answering while Tailscale holds its machine as gone. A host that does not answer as this box
//! resumes from sleep, before its network is up, is tried again within seconds rather than at its
//! backoff.

use std::time::{Duration, Instant};

use mimux_wire::pb::{self, terminal_session_service_client::TerminalSessionServiceClient};
use prost::Message as _;

use super::{
    RemoteFixture, remote_fixture, remote_fixture_on_system_bus, remote_fixture_with_tailnet,
};
use crate::support::{self, fake_logind::FakeLogind};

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

/// Asks to read a file on `notebook` through its Mimux, which the server refuses while it holds
/// `notebook` as not answering.
async fn refused_notebook_read(fixture: &RemoteFixture) {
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
    let refused = pb::file_service_client::FileServiceClient::new(fixture.channel.clone())
        .read_file(pb::ReadFileRequest {
            path: "/srv/notes.txt".to_owned(),
            host: Some("notebook".to_owned()),
            preview: None,
            version_known: None,
        })
        .await
        .unwrap_err();
    assert_eq!(
        pb::ErrorDetail::decode(refused.details()).unwrap().reason(),
        pb::ErrorReason::HostUnavailable,
        "{refused:?}"
    );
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
async fn a_host_refused_a_forwarded_request_is_tried_and_listed_again_without_waiting_out_its_backoff()
 {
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
    let refused = Instant::now();
    refused_notebook_read(&fixture).await;
    let listed = notebook_where(&mut hosts, Duration::from_secs(8), running).await;
    assert!(
        listed.is_some(),
        "notebook answers, but a refused request left it held as not answering for {:?}",
        refused.elapsed()
    );
}

#[tokio::test]
async fn a_machine_tailscale_reports_back_is_tried_at_once_and_again_soon_while_still_silent() {
    // A thirtieth of the real waits: listings every 0.5 s backing off to 4 s, Tailscale polled
    // every 0.5 s.
    let timers = support::RemoteHostTimerDivisor(30);
    let online = super::unavailable::tailnet_status(true, "0001-01-01T00:00:00Z", "");
    let fixture = remote_fixture_with_tailnet(&["alpha"], None, timers, Some(&online)).await;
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

#[tokio::test]
async fn a_refusal_soon_after_one_whose_attempt_brought_no_answer_is_tried_once_its_spacing_opens()
{
    let fixture = remote_fixture(&["alpha"]).await;
    fixture.wait_for_listing(&["alpha"]).await;
    let mut hosts = follow_hosts(&fixture).await;
    std::fs::write(
        fixture.sessions.with_extension("offline"),
        "ssh: connect to host notebook port 22: Connection timed out\n",
    )
    .unwrap();
    refresh(&fixture).await;
    notebook_where(&mut hosts, Duration::from_secs(10), unreachable)
        .await
        .unwrap();

    // The attempt a refused request brings finds notebook not answering and closes the spacing of
    // requested attempts for 3 s.
    let scans = scan_count(&fixture);
    refused_notebook_read(&fixture).await;
    scanned_after(&fixture, scans, Duration::from_secs(10))
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(500)).await;

    // Within that spacing notebook answers for real; its next listing is due only at the 15 s
    // backoff.
    std::fs::remove_file(fixture.sessions.with_extension("offline")).unwrap();
    let refused = Instant::now();
    refused_notebook_read(&fixture).await;
    let listed = notebook_where(&mut hosts, Duration::from_secs(8), running).await;
    assert!(
        listed.is_some(),
        "a refusal within the spacing waited {:?} without an attempt",
        refused.elapsed()
    );
    println!(
        "a refusal within the spacing was tried {:?} after it came",
        refused.elapsed()
    );
}

#[tokio::test]
async fn a_host_a_refused_request_has_tried_and_found_answering_stays_listed_despite_tailscale() {
    // A thirtieth of the real waits: listings every 0.5 s backing off to 4 s, which also bounds how
    // long Tailscale's word holds off `ssh`, and Tailscale read every 2 s while hosts answer.
    let timers = support::RemoteHostTimerDivisor(30);
    let online = super::unavailable::tailnet_status(true, "0001-01-01T00:00:00Z", "");
    let fixture = remote_fixture_with_tailnet(&["alpha"], None, timers, Some(&online)).await;
    fixture.wait_for_listing(&["alpha"]).await;
    let mut hosts = follow_hosts(&fixture).await;
    // Tailscale holds the machine as gone while notebook still answers, then notebook stops.
    super::unavailable::report_tailnet_peer(&fixture, false, &jiff::Timestamp::now().to_string());
    tokio::time::sleep(Duration::from_secs(3)).await;
    std::fs::write(
        fixture.sessions.with_extension("offline"),
        "ssh: connect to host notebook port 22: Connection timed out\n",
    )
    .unwrap();
    notebook_where(&mut hosts, Duration::from_secs(10), |host| {
        host.unavailability.as_ref().is_some_and(|unavailability| {
            unavailability.cause() == pb::RemoteHostUnavailableCause::AsleepOrOff
        })
    })
    .await
    .unwrap();

    // notebook answers again while Tailscale still holds its machine as gone; a session ensured
    // there is refused, and the attempt the refusal asks for lists notebook answering.
    std::fs::remove_file(fixture.sessions.with_extension("offline")).unwrap();
    let refused = TerminalSessionServiceClient::new(fixture.channel.clone())
        .ensure_terminal_session(pb::EnsureTerminalSessionRequest {
            session_name: "alpha".to_owned(),
            host: Some("notebook".to_owned()),
        })
        .await
        .unwrap_err();
    assert_eq!(
        pb::ErrorDetail::decode(refused.details()).unwrap().reason(),
        pb::ErrorReason::HostUnavailable,
        "{refused:?}"
    );
    notebook_where(&mut hosts, Duration::from_secs(2), running)
        .await
        .unwrap();
    let relisted_gone = notebook_where(&mut hosts, Duration::from_secs(3), unreachable).await;
    assert!(
        relisted_gone.is_none(),
        "notebook answered but was listed gone again on Tailscale's word: {relisted_gone:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_host_that_fails_as_this_box_resumes_is_tried_again_within_seconds_not_at_its_backoff() {
    let bus = tempfile::tempdir().unwrap();
    let mut logind = FakeLogind::start(&bus.path().join("system-bus")).await;
    let fixture = remote_fixture_on_system_bus(
        &["alpha"],
        None,
        support::RemoteHostTimerDivisor::WHOLE,
        None,
        Some(logind.address()),
    )
    .await;
    fixture.wait_for_listing(&["alpha"]).await;
    let held = logind.delay_inhibitor().await;
    logind.prepare_for_sleep(true).await;
    held.released().await;

    // This box's network is not up yet as it resumes.
    std::fs::write(
        fixture.sessions.with_extension("offline"),
        "ssh: connect to host notebook port 22: Network is unreachable\n",
    )
    .unwrap();
    logind.prepare_for_sleep(false).await;
    // The server takes its inhibitor again only once it is back up.
    let _held_again = logind.delay_inhibitor().await;
    let mut hosts = follow_hosts(&fixture).await;
    refresh(&fixture).await;
    assert!(
        notebook_where(&mut hosts, Duration::from_secs(10), unreachable)
            .await
            .is_some(),
        "the server never tried notebook while its network was down"
    );

    // A failure that does not come so soon after a resume waits out the 15 s backoff.
    std::fs::remove_file(fixture.sessions.with_extension("offline")).unwrap();
    let network_up = Instant::now();
    let listed = notebook_where(&mut hosts, Duration::from_secs(8), running).await;
    assert!(
        listed.is_some(),
        "notebook answers, but the box that resumed held it as not answering for {:?}",
        network_up.elapsed()
    );
}
