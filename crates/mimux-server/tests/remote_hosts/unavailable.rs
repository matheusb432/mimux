//! A configured host the server holds as not answering: attachments and session creation there
//! are refused at once, naming the host and why it does not answer, a relay the host does not
//! answer marks it so, and Tailscale holding its machine as gone stops `ssh` attempts until
//! someone asks to try it.

use std::time::{Duration, Instant};

use futures_util::StreamExt as _;
use mimux_models::RemoteHostUnavailable;
use mimux_wire::{
    pb::{
        self, CreateProjectTerminalSessionsRequest, project_service_client::ProjectServiceClient,
        terminal_session_service_client::TerminalSessionServiceClient,
    },
    terminal::{TerminalRejection, TerminalServerFrame, decode_terminal_server_frame},
};
use prost::Message as _;

use super::{
    RemoteFixture, open_remote_terminal, remote_fixture, remote_fixture_with_connection,
    remote_fixture_with_tailnet,
};
use crate::support;

/// Bounds a refusal decided from the server's own listing, far below an `ssh` connect timeout.
const REFUSAL_WAIT_MAX: Duration = Duration::from_secs(3);
/// Shortens the waits of the server under test, so its Tailscale polls, its listings of a host
/// nobody follows, and its local network probes come within a test's patience.
const TIMERS: support::RemoteHostTimerDivisor = support::RemoteHostTimerDivisor(30);
/// Shortens the server's waits less than [`TIMERS`], so a check that `ssh` stays skipped ends well
/// before the skip's 12 s cap, even when a loaded machine starts the check seconds late.
const SKIPPING_TIMERS: support::RemoteHostTimerDivisor = support::RemoteHostTimerDivisor(10);

/// A private address that nothing on a test machine's network answers, as a machine asleep at
/// home leaves the address Tailscale last reached it at directly.
const SILENT_HOME_ADDRESS: &str = "10.255.255.1";

/// What the fixture's `tailscale` says of this box and of `notebook`'s machine, `notebook-node`.
#[derive(Clone, Copy, Default)]
struct TailnetStatusReport<'a> {
    online: bool,
    /// Tailscale's zero time when empty, as for each time below.
    last_seen: &'a str,
    last_handshake: &'a str,
    /// Where Tailscale reaches the machine directly; none when empty.
    current_address: &'a str,
    /// The warnings Tailscale's status gives.
    health: &'a [&'a str],
}

impl TailnetStatusReport<'_> {
    fn json(self) -> String {
        let time = |time: &str| {
            if time.is_empty() {
                "0001-01-01T00:00:00Z".to_owned()
            } else {
                time.to_owned()
            }
        };
        let Self {
            online,
            current_address,
            ..
        } = self;
        let last_seen = time(self.last_seen);
        let last_handshake = time(self.last_handshake);
        let health = serde_json::to_string(self.health).unwrap();
        format!(
            r#"{{"BackendState": "Running", "Self": {{"HostName": "test-host", "Online": true}},
  "Health": {health},
  "Peer": {{"nodekey:notebook": {{"HostName": "notebook-node",
    "DNSName": "notebook-node.example-tailnet.ts.net.", "TailscaleIPs": ["100.64.0.9"],
    "Online": {online}, "LastSeen": "{last_seen}", "LastHandshake": "{last_handshake}",
    "CurAddr": "{current_address}"}}}}}}"#
        )
    }
}

/// What the fixture's `tailscale` says of `notebook`'s machine, `notebook-node`: online or gone
/// since `last_seen`, reached directly at `current_address` when it is not empty.
pub(super) fn tailnet_status(online: bool, last_seen: &str, current_address: &str) -> String {
    TailnetStatusReport {
        online,
        last_seen,
        current_address,
        ..TailnetStatusReport::default()
    }
    .json()
}

/// Makes the fixture's `tailscale` report `notebook`'s machine online or gone since `last_seen`,
/// without a direct path to it.
pub(super) fn report_tailnet_peer(fixture: &RemoteFixture, online: bool, last_seen: &str) {
    report_tailnet_status(fixture, &tailnet_status(online, last_seen, ""));
}

fn report_tailnet_status(fixture: &RemoteFixture, status: &str) {
    let path = fixture.sessions.with_file_name("tailscale-status.json");
    std::fs::write(path.with_extension("next"), status).unwrap();
    std::fs::rename(path.with_extension("next"), path).unwrap();
}

async fn last_answered(fixture: &RemoteFixture) -> i64 {
    remote_host(fixture)
        .await
        .connection
        .unwrap()
        .last_seen_unix_millis
        .unwrap()
}

pub(super) fn scan_count(fixture: &RemoteFixture) -> usize {
    std::fs::read_to_string(fixture.sessions.with_extension("scans"))
        .unwrap_or_default()
        .lines()
        .count()
}

/// Waits for the server to hold `notebook` as not answering for `expected`, returning the host.
pub(super) async fn wait_for_cause(
    fixture: &RemoteFixture,
    expected: pb::RemoteHostUnavailableCause,
) -> pb::RemoteHostSessions {
    let mut last = None;
    let found = tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            let host = remote_host(fixture).await;
            if matches!(
                host.listing,
                Some(pb::remote_host_sessions::Listing::Unreachable(_))
            ) && host
                .unavailability
                .as_ref()
                .is_some_and(|unavailability| unavailability.cause() == expected)
            {
                return host;
            }
            last = Some(host);
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await;
    assert!(found.is_ok(), "the server held notebook as {last:?}");
    found.unwrap()
}

#[tokio::test]
async fn a_machine_tailscale_holds_as_gone_is_asleep_since_then_and_tried_only_when_asked() {
    let fixture = remote_fixture_with_connection(&["alpha"], false, SKIPPING_TIMERS).await;
    fixture.wait_for_listing(&["alpha"]).await;
    let answered = remote_host(&fixture)
        .await
        .connection
        .unwrap()
        .last_seen_unix_millis
        .unwrap();
    std::fs::write(
        fixture.sessions.with_extension("offline"),
        "ssh: connect to host notebook port 22: Connection timed out\n",
    )
    .unwrap();
    let gone_at = jiff::Timestamp::now();
    report_tailnet_peer(&fixture, false, &gone_at.to_string());

    let asleep = wait_for_cause(&fixture, pb::RemoteHostUnavailableCause::AsleepOrOff).await;
    let connection = asleep.connection.unwrap();
    assert_eq!(connection.last_seen_unix_millis, Some(answered));
    assert_eq!(
        connection.unavailable_since_unix_millis,
        Some(gone_at.as_millisecond()),
        "the outage dates from Tailscale's last sight of the machine"
    );
    assert_eq!(asleep.last_known_session_names, ["alpha"]);

    let scans = scan_count(&fixture);
    // Several polls and listings of a host nobody follows pass in this wait, shorter than the
    // longest skip, and each session list asks for a listing.
    let quiet_until = Instant::now() + SKIPPING_TIMERS.divide(Duration::from_secs(60));
    while Instant::now() < quiet_until {
        remote_host(&fixture).await;
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(
        scan_count(&fixture),
        scans,
        "the server tried a machine Tailscale holds as gone"
    );
    TerminalSessionServiceClient::new(fixture.channel.clone())
        .refresh_remote_hosts(pb::RefreshRemoteHostsRequest {})
        .await
        .unwrap();
    let tried = tokio::time::timeout(Duration::from_secs(5), async {
        while scan_count(&fixture) == scans {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await;
    assert!(tried.is_ok(), "the user's retry did not try the host");
    assert_eq!(
        wait_for_cause(&fixture, pb::RemoteHostUnavailableCause::AsleepOrOff)
            .await
            .connection
            .unwrap()
            .unavailable_since_unix_millis,
        Some(gone_at.as_millisecond())
    );

    // A report that stays gone holds off ssh no longer than the longest wait between attempts.
    let scans = scan_count(&fixture);
    let retried = tokio::time::timeout(SKIPPING_TIMERS.divide(Duration::from_mins(2)) * 3, async {
        while scan_count(&fixture) == scans {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await;
    assert!(
        retried.is_ok(),
        "the server never tried ssh while Tailscale held the machine as gone"
    );
    let unavailable = rejection(&fixture, "alpha").await;
    assert_eq!(
        unavailable.cause(),
        mimux_models::RemoteHostUnavailableCause::AsleepOrOff
    );
}

#[tokio::test]
async fn an_online_machine_whose_ssh_refuses_is_not_answering_and_one_whose_ssh_times_out_is_unreachable()
 {
    let fixture = remote_fixture_with_connection(&["alpha"], false, TIMERS).await;
    fixture.wait_for_listing(&["alpha"]).await;
    report_tailnet_peer(&fixture, true, "0001-01-01T00:00:00Z");
    std::fs::write(
        fixture.sessions.with_extension("offline"),
        "ssh: connect to host notebook port 22: Connection refused\n",
    )
    .unwrap();
    // Something refused at the address, which does not tell that the host's Mimux is at fault.
    wait_for_cause(&fixture, pb::RemoteHostUnavailableCause::NotAnswering).await;
    assert_eq!(
        pings(&fixture),
        Vec::<String>::new(),
        "an address that refused needs no ping"
    );

    std::fs::write(
        fixture.sessions.with_extension("offline"),
        "ssh: connect to host notebook port 22: Connection timed out\n",
    )
    .unwrap();
    let unreachable =
        wait_for_cause(&fixture, pb::RemoteHostUnavailableCause::NetworkUnreachable).await;
    let connection = unreachable.connection.unwrap();
    assert_eq!(
        connection.unavailable_since_unix_millis, connection.last_seen_unix_millis,
        "without Tailscale's sight of it going, the outage dates from the last answer"
    );
}

#[tokio::test]
async fn a_tab_whose_relay_times_out_on_a_machine_silent_at_home_reads_as_asleep() {
    let fixture = remote_fixture_with_tailnet(
        &["alpha"],
        None,
        support::RemoteHostTimerDivisor::WHOLE,
        Some(&tailnet_status(
            true,
            "0001-01-01T00:00:00Z",
            &format!("{SILENT_HOME_ADDRESS}:41641"),
        )),
    )
    .await;
    fixture.wait_for_listing(&["alpha"]).await;
    std::fs::write(
        fixture.sessions.with_extension("offline"),
        "ssh: connect to host notebook port 22: Connection timed out\n",
    )
    .unwrap();

    // Tailscale still holds the machine as online and no scan has failed yet, so only the probe
    // the failed relay makes tells a machine asleep at home from network trouble.
    let unavailable = rejection(&fixture, "alpha").await;
    assert_eq!(
        unavailable.cause(),
        mimux_models::RemoteHostUnavailableCause::AsleepOrOff,
        "{unavailable:?}"
    );
    assert_eq!(
        std::fs::read_to_string(fixture.sessions.with_extension("relay-attempts")).unwrap(),
        "relay\n"
    );
}

#[tokio::test]
async fn a_host_nobody_follows_is_still_listed_so_its_last_answer_stays_current() {
    let fixture = remote_fixture_with_connection(&["alpha"], false, TIMERS).await;
    fixture.wait_for_listing(&["alpha"]).await;
    let scans = scan_count(&fixture);
    let first = last_answered(&fixture).await;
    let relisted = tokio::time::timeout(Duration::from_secs(10), async {
        while last_answered(&fixture).await <= first || scan_count(&fixture) <= scans {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await;
    assert!(
        relisted.is_ok(),
        "the host was listed {} times without a follower",
        scan_count(&fixture) - scans
    );
}

#[tokio::test]
async fn a_host_listed_as_unreachable_refuses_attaching_and_creating_without_connecting() {
    let fixture =
        remote_fixture_with_connection(&["alpha"], true, support::RemoteHostTimerDivisor::WHOLE)
            .await;
    wait_for_unreachable(&fixture).await;

    let started = Instant::now();
    let unavailable = rejection(&fixture, "alpha").await;
    assert!(
        started.elapsed() < REFUSAL_WAIT_MAX,
        "the refusal took {:?}",
        started.elapsed()
    );
    assert_eq!(unavailable.host().as_ref(), "notebook");
    assert_eq!(
        unavailable.reason(),
        "cannot reach notebook: host unreachable"
    );
    assert!(
        !fixture.sessions.with_extension("relay-attempts").exists(),
        "the server attempted a relay to a host it holds as unreachable"
    );

    let refused = ProjectServiceClient::new(fixture.channel.clone())
        .create_project_terminal_sessions(CreateProjectTerminalSessionsRequest {
            project_id: "ALP".to_owned(),
            session_names: vec!["alpha-1".to_owned()],
            host: Some("notebook".to_owned()),
        })
        .await
        .unwrap_err();
    assert_eq!(refused.code(), tonic::Code::Unavailable);
    assert_eq!(refused.message(), "notebook is not answering");
    let detail = pb::ErrorDetail::decode(refused.details()).unwrap();
    assert_eq!(detail.reason(), pb::ErrorReason::HostUnavailable);
    assert_eq!(detail.host_unavailable.unwrap().host, "notebook");
    assert!(
        !std::fs::read_to_string(&fixture.sessions)
            .unwrap()
            .contains("alpha-1"),
        "the refused session was created"
    );
}

#[tokio::test]
async fn a_relay_the_host_does_not_answer_is_refused_and_lists_the_host_as_unreachable() {
    let fixture = remote_fixture(&["alpha-3"]).await;
    fixture.wait_for_listing(&["alpha-3"]).await;
    std::fs::write(
        fixture.sessions.with_extension("offline"),
        "ssh: connect to host notebook port 22: Connection timed out\n",
    )
    .unwrap();

    let unavailable = rejection(&fixture, "alpha-3").await;
    assert_eq!(unavailable.host().as_ref(), "notebook");
    assert!(
        unavailable.reason().contains("Connection timed out"),
        "{unavailable:?}"
    );
    assert!(
        !unavailable.reason().contains("alpha-3"),
        "the host's reason names the attempt's session: {unavailable:?}"
    );
    assert!(
        unavailable.last_reached().is_some(),
        "the host was listed before its relay failed"
    );
    assert_eq!(
        std::fs::read_to_string(fixture.sessions.with_extension("relay-attempts")).unwrap(),
        "relay\n"
    );
    let host = remote_host(&fixture).await;
    assert!(
        matches!(
            host.listing,
            Some(pb::remote_host_sessions::Listing::Unreachable(_))
        ),
        "{host:?}"
    );
    assert_eq!(host.last_known_session_names, ["alpha-3"]);
}

#[tokio::test]
async fn a_tab_whose_relay_loses_its_host_ends_and_is_refused_at_once_without_another_relay() {
    let fixture = remote_fixture(&["alpha"]).await;
    fixture.wait_for_listing(&["alpha"]).await;
    std::fs::write(fixture.sessions.with_extension("vanishes"), "").unwrap();
    let mut terminal = fixture.attach("alpha").await;

    std::fs::write(
        fixture.sessions.with_extension("offline"),
        "ssh: connect to host notebook port 22: Connection timed out\n",
    )
    .unwrap();
    std::fs::write(
        fixture.sessions.with_extension("vanished"),
        "Timeout, server notebook not responding.\n",
    )
    .unwrap();
    let frames = tokio::time::timeout(Duration::from_secs(10), async {
        let mut frames = Vec::new();
        while let Some(Ok(frame)) = terminal.next().await {
            frames.push(decode_terminal_server_frame(frame).unwrap());
        }
        frames
    })
    .await;
    assert!(
        frames
            .as_ref()
            .is_ok_and(|frames| !frames.contains(&TerminalServerFrame::Ended)),
        "the stream of a host the relay lost ends without saying its session ended: {frames:?}"
    );

    let started = Instant::now();
    let unavailable = rejection(&fixture, "alpha").await;
    assert!(
        started.elapsed() < REFUSAL_WAIT_MAX,
        "the refusal took {:?}",
        started.elapsed()
    );
    assert!(
        unavailable.reason().contains("not responding"),
        "{unavailable:?}"
    );
    assert!(
        !fixture.sessions.with_extension("relay-attempts").exists(),
        "the server tried another relay to a host its relay had lost"
    );
}

/// The `tailscale ping` commands the server ran, each with its arguments.
fn pings(fixture: &RemoteFixture) -> Vec<String> {
    std::fs::read_to_string(fixture.sessions.with_file_name("tailscale-pings"))
        .unwrap_or_default()
        .lines()
        .map(str::to_owned)
        .collect()
}

/// Makes the fixture's `tailscale ping` get a reply, or none.
fn answer_pings(fixture: &RemoteFixture, answers: bool) {
    let answer = if answers { "pong" } else { "silent" };
    std::fs::write(fixture.sessions.with_file_name("tailscale-ping"), answer).unwrap();
}

#[tokio::test]
async fn a_machine_tailscale_lists_online_that_answers_no_ping_is_asleep_since_its_last_handshake()
{
    // The server starts while the machine is away, so it never reached the host. The machine's
    // `LastSeen` is left from an earlier time it went offline.
    let last_handshake = jiff::Timestamp::now() - jiff::SignedDuration::from_hours(1);
    let last_seen = last_handshake - jiff::SignedDuration::from_hours(5);
    let status = TailnetStatusReport {
        online: true,
        last_seen: &last_seen.to_string(),
        last_handshake: &last_handshake.to_string(),
        ..TailnetStatusReport::default()
    };
    let fixture = remote_fixture_with_tailnet(
        &["alpha"],
        Some("ssh: connect to host notebook-node port 22: Connection timed out\n"),
        SKIPPING_TIMERS,
        Some(&status.json()),
    )
    .await;
    answer_pings(&fixture, false);

    let asleep = wait_for_cause(&fixture, pb::RemoteHostUnavailableCause::AsleepOrOff).await;
    let connection = asleep.connection.unwrap();
    assert_eq!(connection.last_seen_unix_millis, None);
    assert_eq!(
        connection.unavailable_since_unix_millis,
        Some(last_handshake.as_millisecond()),
        "the outage dates from this box's last handshake with the machine"
    );
    assert!(
        pings(&fixture).len() >= 2,
        "one ping without a reply named the machine asleep: {:?}",
        pings(&fixture)
    );
    assert_eq!(
        pings(&fixture).first().map(String::as_str),
        Some("ping --c 1 --until-direct=false --timeout 3000ms 100.64.0.9")
    );

    // While the machine answers no ping, session lists bring no ssh attempts, and the pings that
    // check whether it answers again keep their spacing.
    let scans = scan_count(&fixture);
    let pinged = pings(&fixture).len();
    let quiet_for = SKIPPING_TIMERS.divide(Duration::from_secs(60));
    let quiet_until = Instant::now() + quiet_for;
    while Instant::now() < quiet_until {
        remote_host(&fixture).await;
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(
        scan_count(&fixture),
        scans,
        "the server tried a machine that answers no ping"
    );
    let ping_spacing = SKIPPING_TIMERS.divide(Duration::from_secs(30));
    let pinged_since = pings(&fixture).len() - pinged;
    let pings_max = usize::try_from(quiet_for.as_millis() / ping_spacing.as_millis()).unwrap() + 1;
    assert!(
        pinged_since <= pings_max,
        "the server pinged {pinged_since} times in {quiet_for:?}"
    );
    let refused = rejection(&fixture, "alpha").await;
    assert_eq!(
        refused.cause(),
        mimux_models::RemoteHostUnavailableCause::AsleepOrOff
    );

    // A machine that answers the ping again is tried at once, and its silent ssh reads as the
    // network's fault.
    answer_pings(&fixture, true);
    let unreachable =
        wait_for_cause(&fixture, pb::RemoteHostUnavailableCause::NetworkUnreachable).await;
    assert!(scan_count(&fixture) > scans);
    assert_eq!(
        unreachable
            .connection
            .unwrap()
            .unavailable_since_unix_millis,
        None,
        "a machine that answers is not dated as gone"
    );
}

#[tokio::test]
async fn a_ping_unanswered_while_tailscale_warns_of_this_boxs_own_link_names_no_cause() {
    let network_down = TailnetStatusReport {
        online: true,
        health: &[
            "Tailscale cannot connect because the network is down. Check your Internet connection.",
        ],
        ..TailnetStatusReport::default()
    };
    let fixture = remote_fixture_with_tailnet(
        &["alpha"],
        Some("ssh: connect to host notebook-node port 22: Connection timed out\n"),
        TIMERS,
        Some(&network_down.json()),
    )
    .await;
    answer_pings(&fixture, false);

    // Each ping gets no reply, but each status read after it warns that this box's network is
    // down, so the host keeps the wording from before pings and its ssh is still tried.
    wait_for_cause(&fixture, pb::RemoteHostUnavailableCause::NetworkUnreachable).await;
    let scans = scan_count(&fixture);
    let pinged_enough = tokio::time::timeout(Duration::from_secs(15), async {
        while pings(&fixture).len() < 3 {
            let host = remote_host(&fixture).await;
            assert_eq!(
                host.unavailability.unwrap().cause(),
                pb::RemoteHostUnavailableCause::NetworkUnreachable
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await;
    assert!(pinged_enough.is_ok(), "pinged {:?}", pings(&fixture));
    assert!(
        scan_count(&fixture) > scans,
        "pings without a reply held off ssh"
    );

    // Once Tailscale no longer warns, pings without a reply name the machine asleep.
    report_tailnet_status(
        &fixture,
        &TailnetStatusReport {
            online: true,
            ..TailnetStatusReport::default()
        }
        .json(),
    );
    wait_for_cause(&fixture, pb::RemoteHostUnavailableCause::AsleepOrOff).await;
}

#[tokio::test]
async fn a_refusal_after_pings_without_a_reply_outdates_them() {
    let fixture = remote_fixture_with_tailnet(
        &["alpha"],
        Some("ssh: connect to host notebook-node port 22: Connection timed out\n"),
        TIMERS,
        Some(&tailnet_status(true, "", "")),
    )
    .await;
    answer_pings(&fixture, false);
    wait_for_cause(&fixture, pb::RemoteHostUnavailableCause::AsleepOrOff).await;

    // The machine woke before its `sshd` started; the user's retry reaches it.
    std::fs::write(
        fixture.sessions.with_extension("offline"),
        "ssh: connect to host notebook-node port 22: Connection refused\n",
    )
    .unwrap();
    TerminalSessionServiceClient::new(fixture.channel.clone())
        .refresh_remote_hosts(pb::RefreshRemoteHostsRequest {})
        .await
        .unwrap();
    wait_for_cause(&fixture, pb::RemoteHostUnavailableCause::NotAnswering).await;

    // Several ping spacings pass, in which the pings from before the refusal would hold the
    // machine as gone again.
    let watched_until = Instant::now() + TIMERS.divide(Duration::from_secs(30)) * 4;
    while Instant::now() < watched_until {
        assert_eq!(
            remote_host(&fixture).await.unavailability.unwrap().cause(),
            pb::RemoteHostUnavailableCause::NotAnswering
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// Attaches the host's `session` and returns the host the server's rejection names.
async fn rejection(fixture: &RemoteFixture, session: &str) -> RemoteHostUnavailable {
    let mut terminal = open_remote_terminal(fixture.server.port(), session).await;
    let frame = tokio::time::timeout(Duration::from_secs(10), terminal.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    let frame = decode_terminal_server_frame(frame).unwrap();
    let unavailable = match &frame {
        TerminalServerFrame::Rejected {
            error: TerminalRejection::HostUnavailable(unavailable),
        } => Some(unavailable.clone()),
        _ => None,
    };
    assert!(
        unavailable.is_some(),
        "the server answered {frame:?} instead of naming the unavailable host"
    );
    unavailable.unwrap()
}

pub(super) async fn remote_host(fixture: &RemoteFixture) -> pb::RemoteHostSessions {
    TerminalSessionServiceClient::new(fixture.channel.clone())
        .list_terminal_sessions(pb::ListTerminalSessionsRequest {})
        .await
        .unwrap()
        .into_inner()
        .remote_hosts
        .remove(0)
}

pub(super) async fn wait_for_unreachable(fixture: &RemoteFixture) {
    TerminalSessionServiceClient::new(fixture.channel.clone())
        .refresh_remote_hosts(pb::RefreshRemoteHostsRequest {})
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(15), async {
        while !matches!(
            remote_host(fixture).await.listing,
            Some(pb::remote_host_sessions::Listing::Unreachable(_))
        ) {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .unwrap();
}
