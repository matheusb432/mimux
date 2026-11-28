#![cfg(target_os = "linux")]
#![allow(clippy::unwrap_used, reason = "unwrap can be used in test setup")]

//! Puts a configured host to sleep in the [network lab](crate::support::network_lab) and checks
//! that every path to it goes silent, then answers again once it resumes, that a server watching
//! it refuses its tabs and sessions at once while it sleeps, and that the watching server tells a
//! sleeping box, from its local network probe and from Tailscale, apart from one whose Mimux
//! stopped, without listing it over `ssh` while Tailscale holds the box as gone. A box that wakes
//! after the watching server backed off to its longest wait is listed again, and its tabs
//! admitted, within its shortest wait of answering, and the watching server logs its going and its
//! return once each.

use std::{
    net::SocketAddr, os::unix::fs::PermissionsExt as _, path::Path, process::Stdio, time::Instant,
};

use futures_util::StreamExt as _;
use mimux_models::{HostSession, RemoteHost, RemoteHostUnavailable, SessionName};
use mimux_wire::{
    pb::{
        self, project_service_client::ProjectServiceClient, remote_host_sessions::Listing,
        system_settings_service_client::SystemSettingsServiceClient,
        terminal_session_service_client::TerminalSessionServiceClient,
    },
    terminal::{
        TerminalDimensions, TerminalHello, TerminalRejection, TerminalServerFrame, TerminalTarget,
        TerminalVisibility, decode_terminal_server_frame, encode_terminal_hello,
    },
};
use prost::Message as _;
use tokio::time::{Duration, timeout};

use crate::support::{
    self,
    network_lab::{LabBox, NetworkLab},
    streaming::StreamConnection,
};

/// Answers as the sleeping box's Mimux does over `ssh`: it lists one session, relays it with the
/// frames in `relay-frames` beside it, and its activity stream fails as a stopped server's does.
/// While `stopped` exists beside it, every command fails as one whose server does not run.
const BOX_MIMUX: &str = r#"#!/bin/sh
if test -f "$(dirname "$0")/stopped"; then echo 'mimux: the server is not running' >&2; exit 5; fi
case "$*" in
  "terminal relay") cat "$(dirname "$0")/relay-frames"; cat > /dev/null ;;
  "terminal list --json") printf '["alpha"]' ;;
  "terminal panes --json")
    printf '[{"session_name":"alpha","panes":[{"pane_id":"%%1","active":true,"foreground_command":"zsh","title":null}]}]' ;;
  "terminal activity watch"*) echo 'mimux: the server is not running' >&2; exit 5 ;;
  *) printf 'unexpected mimux command: %s\n' "$*" >&2; exit 64 ;;
esac
"#;

/// How long a path to a paused box is given to answer; an answer, a refusal, or a close comes
/// far sooner from a box that is awake or whose server stopped.
const SILENCE_WAIT: Duration = Duration::from_secs(1);
/// Bounds a wait for the watching server to see the host go or come back, above the connect
/// timeout of the `ssh` that lists the host's sessions.
const LISTING_WAIT_MAX: Duration = Duration::from_secs(20);

#[tokio::test(flavor = "multi_thread")]
async fn a_paused_box_is_silent_on_every_path_until_it_resumes() {
    let Some(mut lab) =
        NetworkLab::enter("sleeping_box::a_paused_box_is_silent_on_every_path_until_it_resumes")
    else {
        return;
    };
    let notebook = lab.add_box("notebook");
    write_executable(&notebook.login_directory().join("mimux"), BOX_MIMUX);
    let notebook_root = tempfile::tempdir().unwrap();
    let notebook_server = start_box_server(&notebook, notebook_root.path());
    let _tailnet = notebook.forward_to_loopback(notebook_server.port());
    let notebook_https = notebook.socket_address(notebook_server.port());
    let watcher_root = tempfile::tempdir().unwrap();
    let watcher = start_watcher(&lab, watcher_root.path(), WATCHER_TIMERS);
    let watcher_channel = support::connect(watcher.port()).await;
    wait_for_listing(&watcher_channel, |listing| {
        matches!(listing, Listing::Running(running) if running.session_names == ["alpha"])
    })
    .await;
    let mut established =
        SystemSettingsServiceClient::new(support::connect_at(notebook_https).await);
    established
        .get_system_settings(pb::GetSystemSettingsRequest {})
        .await
        .unwrap();
    StreamConnection::connect(
        support::stream_bootstrap_at(notebook_https).await,
        &origin(notebook_https),
    )
    .await
    .unwrap();
    let paused_bootstrap = support::stream_bootstrap_at(notebook_https).await;

    notebook.pause();
    refresh(&watcher_channel).await;
    let connecting = timeout(SILENCE_WAIT, tokio::net::TcpStream::connect(notebook_https)).await;
    assert!(
        connecting.is_err(),
        "connecting to a paused box ended with {connecting:?} instead of timing out"
    );
    let calling = timeout(
        SILENCE_WAIT,
        established.get_system_settings(pb::GetSystemSettingsRequest {}),
    )
    .await;
    assert!(
        calling.is_err(),
        "a call on an open connection to a paused box ended with {calling:?}"
    );
    let streaming = timeout(
        SILENCE_WAIT,
        StreamConnection::connect(paused_bootstrap, &origin(notebook_https)),
    )
    .await;
    assert!(
        streaming.is_err(),
        "a WebTransport connection to a paused box ended with {:?}",
        streaming.map(|connected| connected.map(|_| ()))
    );
    let reaching = ssh_true(&lab, "notebook").await;
    assert!(
        !reaching.status.success()
            && String::from_utf8_lossy(&reaching.stderr).contains("Connection timed out"),
        "ssh to a paused box did not time out: {reaching:?}"
    );
    let unreachable = wait_for_listing(&watcher_channel, |listing| {
        matches!(listing, Listing::Unreachable(_))
    })
    .await;
    let pause = notebook.pause_state().unwrap();
    let silent_since = pause
        .started_at()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis();
    let outage = unreachable.connection.unwrap();
    assert!(
        outage
            .disconnected_since_unix_millis
            .is_some_and(|since| u128::try_from(since).unwrap() >= silent_since),
        "the watching server dates the outage before notebook went silent {:?} ago: {outage:?}",
        pause.elapsed()
    );

    notebook.resume();
    SystemSettingsServiceClient::new(support::connect_at(notebook_https).await)
        .get_system_settings(pb::GetSystemSettingsRequest {})
        .await
        .unwrap();
    StreamConnection::connect(
        support::stream_bootstrap_at(notebook_https).await,
        &origin(notebook_https),
    )
    .await
    .unwrap();
    let reaching = ssh_true(&lab, "notebook").await;
    assert!(reaching.status.success(), "{reaching:?}");
    refresh(&watcher_channel).await;
    wait_for_listing(&watcher_channel, |listing| {
        matches!(listing, Listing::Running(running) if running.session_names == ["alpha"])
    })
    .await;
}

/// Bounds a refusal the watching server decides from its own listing, far below the 10 s connect
/// timeout of the `ssh` that relays a terminal.
const REFUSAL_WAIT_MAX: Duration = Duration::from_secs(3);

#[tokio::test(flavor = "multi_thread")]
async fn a_sleeping_box_refuses_its_tabs_and_sessions_at_once_until_it_answers_again() {
    let Some(mut lab) = NetworkLab::enter(
        "sleeping_box::a_sleeping_box_refuses_its_tabs_and_sessions_at_once_until_it_answers_again",
    ) else {
        return;
    };
    let notebook = lab.add_box("notebook");
    write_executable(&notebook.login_directory().join("mimux"), BOX_MIMUX);
    crate::remote_hosts::write_relay_frames(notebook.login_directory());
    let watcher_root = tempfile::tempdir().unwrap();
    let watcher = start_watcher(&lab, watcher_root.path(), WATCHER_TIMERS);
    let watcher_channel = support::connect(watcher.port()).await;
    let project_directory = watcher_root.path().join("alpha");
    std::fs::create_dir(&project_directory).unwrap();
    let mut projects = ProjectServiceClient::new(watcher_channel.clone());
    projects
        .create_project(support::create_project_request(&support::new_project(
            "ALP",
            "Alpha",
            &project_directory,
            "alpha",
        )))
        .await
        .unwrap();
    wait_for_listing(&watcher_channel, |listing| {
        matches!(listing, Listing::Running(running) if running.session_names == ["alpha"])
    })
    .await;
    assert!(
        matches!(
            attach(watcher.port()).await,
            TerminalServerFrame::Hello { .. }
        ),
        "an awake box's session attaches"
    );

    notebook.pause();
    refresh(&watcher_channel).await;
    wait_for_listing(&watcher_channel, |listing| {
        matches!(listing, Listing::Unreachable(_))
    })
    .await;
    let started = Instant::now();
    let refused = attach(watcher.port()).await;
    let refused_after = started.elapsed();
    let unavailable = host_unavailable(&refused);
    assert!(
        unavailable.is_some(),
        "attaching on a sleeping box answered {refused:?}"
    );
    let unavailable = unavailable.unwrap();
    assert!(
        refused_after < REFUSAL_WAIT_MAX,
        "attaching on a sleeping box was refused after {refused_after:?}"
    );
    assert_eq!(unavailable.host().as_ref(), "notebook");
    assert!(
        unavailable.last_reached().is_some(),
        "the watching server reached notebook before it slept: {unavailable:?}"
    );

    let started = Instant::now();
    let creating = projects
        .create_project_terminal_sessions(pb::CreateProjectTerminalSessionsRequest {
            project_id: "ALP".to_owned(),
            session_names: vec!["alpha-1".to_owned()],
            host: Some("notebook".to_owned()),
        })
        .await
        .unwrap_err();
    assert!(
        started.elapsed() < REFUSAL_WAIT_MAX,
        "creating a session on a sleeping box was refused after {:?}",
        started.elapsed()
    );
    assert_eq!(creating.code(), tonic::Code::Unavailable);
    let detail = pb::ErrorDetail::decode(creating.details()).unwrap();
    assert_eq!(detail.reason(), pb::ErrorReason::HostUnavailable);
    assert_eq!(detail.host_unavailable.unwrap().host, "notebook");

    // The watching server still holds notebook as asleep; each refusal asks it to look again.
    notebook.resume();
    let attached = timeout(LISTING_WAIT_MAX, attach_until_admitted(watcher.port())).await;
    assert!(
        attached.is_ok(),
        "a box that woke was still refused after {LISTING_WAIT_MAX:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_sleeping_box_reads_as_asleep_and_a_box_whose_mimux_stopped_as_up_but_not_answering() {
    let Some(mut lab) = NetworkLab::enter(
        "sleeping_box::a_sleeping_box_reads_as_asleep_and_a_box_whose_mimux_stopped_as_up_but_not_answering",
    ) else {
        return;
    };
    let notebook = lab.add_box("notebook");
    write_executable(&notebook.login_directory().join("mimux"), BOX_MIMUX);
    let watcher_root = tempfile::tempdir().unwrap();
    let executables = watcher_root.path().join("bin");
    let tailnet = TailnetReport {
        status: executables.join("tailscale-status.json"),
        lan_address: notebook.address(),
    };
    tailnet.report(true, "0001-01-01T00:00:00Z");
    let watcher = start_watcher(&lab, watcher_root.path(), SKIPPING_WATCHER_TIMERS);
    let watcher_channel = support::connect(watcher.port()).await;
    wait_for_listing(&watcher_channel, |listing| {
        matches!(listing, Listing::Running(running) if running.session_names == ["alpha"])
    })
    .await;

    let stopped = notebook.login_directory().join("stopped");
    std::fs::write(&stopped, "").unwrap();
    refresh(&watcher_channel).await;
    wait_for_cause(
        &watcher_channel,
        pb::RemoteHostUnavailableCause::MimuxNotAnswering,
    )
    .await;
    std::fs::remove_file(&stopped).unwrap();
    refresh(&watcher_channel).await;
    wait_for_listing(&watcher_channel, |listing| {
        matches!(listing, Listing::Running(_))
    })
    .await;

    // Tailscale still holds the box as online, as it does for about a minute after a suspend; the
    // local network probe that finds the box silent tells it is asleep.
    notebook.pause();
    refresh(&watcher_channel).await;
    let asleep = wait_for_cause(
        &watcher_channel,
        pb::RemoteHostUnavailableCause::AsleepOrOff,
    )
    .await;
    let pause = notebook.pause_state().unwrap();
    let paused_at = jiff::Timestamp::try_from(pause.started_at()).unwrap();
    let answered = asleep.connection.unwrap().last_seen_unix_millis.unwrap();
    assert!(
        answered <= paused_at.as_millisecond() + 1,
        "notebook answered after it slept {:?} ago",
        pause.elapsed()
    );

    tailnet.report(false, &paused_at.to_string());
    let dated = timeout(LISTING_WAIT_MAX, async {
        while asleep_since(&watcher_channel).await != Some(paused_at.as_millisecond()) {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await;
    assert!(
        dated.is_ok(),
        "the outage is not dated from Tailscale's last sight of notebook"
    );
    let attempts = listing_attempts(&executables);
    // Several Tailscale polls and listings of a host nobody follows pass in this wait, shorter than
    // the longest skip, and each session list asks for a listing.
    let quiet_until = Instant::now() + Duration::from_secs(8);
    let mut sessions = TerminalSessionServiceClient::new(watcher_channel.clone());
    while Instant::now() < quiet_until {
        sessions
            .list_terminal_sessions(pb::ListTerminalSessionsRequest {})
            .await
            .unwrap();
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(
        listing_attempts(&executables),
        attempts,
        "the watching server tried listing a box Tailscale holds as gone"
    );

    // A box that answers on the local network is listed again while Tailscale still holds it as
    // gone, well before the longest skip ends.
    notebook.resume();
    let resumed = Instant::now();
    wait_for_listing(&watcher_channel, |listing| {
        matches!(listing, Listing::Running(running) if running.session_names == ["alpha"])
    })
    .await;
    assert!(
        resumed.elapsed() < Duration::from_secs(12),
        "a box that answered at home was listed {:?} after it woke",
        resumed.elapsed()
    );
}

/// Shortens the watching server's waits a fifth: listings every 3 s backing off to 24 s, and
/// Tailscale polled every 3 s while a host is away.
const RETURNING_WATCHER_TIMERS: support::RemoteHostTimerDivisor =
    support::RemoteHostTimerDivisor(5);

#[tokio::test(flavor = "multi_thread")]
async fn a_box_that_wakes_is_noticed_and_its_tabs_admitted_within_seconds_not_at_its_backoff() {
    let Some(mut lab) = NetworkLab::enter(
        "sleeping_box::a_box_that_wakes_is_noticed_and_its_tabs_admitted_within_seconds_not_at_its_backoff",
    ) else {
        return;
    };
    let notebook = lab.add_box("notebook");
    write_executable(&notebook.login_directory().join("mimux"), BOX_MIMUX);
    crate::remote_hosts::write_relay_frames(notebook.login_directory());
    let watcher_root = tempfile::tempdir().unwrap();
    let tailnet = TailnetReport {
        status: watcher_root.path().join("bin/tailscale-status.json"),
        lan_address: notebook.address(),
    };
    tailnet.report(true, "0001-01-01T00:00:00Z");
    let watcher = start_watcher(&lab, watcher_root.path(), RETURNING_WATCHER_TIMERS);
    // Followed as a client follows hosts, without the listing each session list asks for.
    let mut hosts = support::open_stream(
        watcher.port(),
        pb::stream_open::Request::RemoteHosts(pb::WatchRemoteHostsRequest {
            held_fingerprint: None,
        }),
    )
    .await;
    notebook_where(&mut hosts, |host| {
        matches!(&host.listing, Some(Listing::Running(running)) if running.session_names == ["alpha"])
    })
    .await;

    notebook.pause();
    let paused_at =
        jiff::Timestamp::try_from(notebook.pause_state().unwrap().started_at()).unwrap();
    tailnet.report(false, &paused_at.to_string());
    notebook_where(&mut hosts, |host| {
        cause_is(host, pb::RemoteHostUnavailableCause::AsleepOrOff)
    })
    .await;
    // Asleep this long, the watching server waits its longest between attempts.
    let backoff_max = RETURNING_WATCHER_TIMERS.divide(Duration::from_mins(2));
    tokio::time::sleep(backoff_max).await;

    // The box wakes and Tailscale reports it back, but its Mimux answers a moment later.
    let stopped = notebook.login_directory().join("stopped");
    std::fs::write(&stopped, "").unwrap();
    notebook.resume();
    tailnet.report(true, "0001-01-01T00:00:00Z");
    notebook_where(&mut hosts, |host| {
        cause_is(host, pb::RemoteHostUnavailableCause::MimuxNotAnswering)
    })
    .await;
    std::fs::remove_file(&stopped).unwrap();
    let answering = Instant::now();
    notebook_where(&mut hosts, |host| {
        matches!(host.listing, Some(Listing::Running(_)))
    })
    .await;
    let noticed = answering.elapsed();
    assert!(
        matches!(
            attach(watcher.port()).await,
            TerminalServerFrame::Hello { .. }
        ),
        "the watching server refused a tab on a box it lists as answering"
    );
    let admitted = answering.elapsed();
    println!(
        "notebook's Mimux answered again; listed as answering after {noticed:?}, tab admitted \
         after {admitted:?}"
    );
    assert!(
        admitted < backoff_max / 2,
        "a tab on a box that answered again was admitted after {admitted:?}, near the longest \
         wait {backoff_max:?}"
    );

    let log = watcher_root
        .path()
        .join("xdg-state/mimux/logs/mimux-server.jsonl");
    let transitions = std::fs::read_to_string(&log)
        .unwrap_or_default()
        .lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .filter(|event| event["fields"]["host"] == "notebook")
        .filter_map(|event| event["fields"]["message"].as_str().map(str::to_owned))
        .filter(|message| message.starts_with("remote host"))
        .collect::<Vec<_>>();
    assert_eq!(
        transitions,
        ["remote host stopped answering", "remote host answers again"],
        "the watching server's log at {}",
        log.display()
    );
}

/// Whether the watching server holds notebook as not answering for `expected`.
fn cause_is(host: &pb::RemoteHostSessions, expected: pb::RemoteHostUnavailableCause) -> bool {
    matches!(host.listing, Some(Listing::Unreachable(_)))
        && host
            .unavailability
            .as_ref()
            .is_some_and(|unavailability| unavailability.cause() == expected)
}

/// Waits for the followed listings to show notebook as `accepts` does, returning the host.
async fn notebook_where(
    hosts: &mut support::streaming::ClientStream,
    accepts: impl Fn(&pb::RemoteHostSessions) -> bool,
) -> pb::RemoteHostSessions {
    let mut last = None;
    let found = timeout(LISTING_WAIT_MAX, async {
        loop {
            let response = hosts
                .message::<pb::WatchRemoteHostsResponse>()
                .await
                .unwrap()
                .unwrap();
            let host = response
                .remote_hosts
                .into_iter()
                .find(|host| host.host == "notebook");
            if let Some(host) = host.as_ref().filter(|host| accepts(host)) {
                return host.clone();
            }
            last = host;
        }
    })
    .await;
    assert!(
        found.is_ok(),
        "the watching server listed notebook as {last:?}"
    );
    found.unwrap()
}

/// What the watching server's `tailscale` reports of notebook's machine, which it reaches
/// directly at `lan_address` while it is online.
struct TailnetReport {
    status: std::path::PathBuf,
    lan_address: std::net::Ipv4Addr,
}

impl TailnetReport {
    fn report(&self, online: bool, last_seen: &str) {
        let current_address = if online {
            format!("{}:41641", self.lan_address)
        } else {
            String::new()
        };
        let status = format!(
            r#"{{"BackendState": "Running", "Self": {{"HostName": "watcher", "Online": true}},
  "Peer": {{"nodekey:notebook": {{"HostName": "notebook",
    "DNSName": "notebook.example-tailnet.ts.net.", "TailscaleIPs": ["100.64.0.9"],
    "Online": {online}, "LastSeen": "{last_seen}", "CurAddr": "{current_address}"}}}}}}"#
        );
        std::fs::create_dir_all(self.status.parent().unwrap()).unwrap();
        std::fs::write(self.status.with_extension("next"), status).unwrap();
        std::fs::rename(self.status.with_extension("next"), &self.status).unwrap();
    }
}

/// How many `ssh` connections the watching server tried to list notebook's sessions; its agent
/// observation keeps its own retries.
fn listing_attempts(executables: &Path) -> usize {
    std::fs::read_to_string(executables.join("ssh-attempts"))
        .unwrap_or_default()
        .lines()
        .filter(|command| command.contains("'mimux' 'terminal' 'panes'"))
        .count()
}

/// When the watching server dates notebook's sleep from, once it holds notebook as asleep.
async fn asleep_since(channel: &support::Channel) -> Option<i64> {
    wait_for_cause(channel, pb::RemoteHostUnavailableCause::AsleepOrOff)
        .await
        .connection
        .and_then(|connection| connection.unavailable_since_unix_millis)
}

/// Waits for the watching server to hold notebook as not answering for `expected`, returning the
/// host.
async fn wait_for_cause(
    channel: &support::Channel,
    expected: pb::RemoteHostUnavailableCause,
) -> pb::RemoteHostSessions {
    wait_for_listing_with(channel, |host| {
        matches!(host.listing, Some(Listing::Unreachable(_)))
            && host
                .unavailability
                .as_ref()
                .is_some_and(|unavailability| unavailability.cause() == expected)
    })
    .await
}

/// Attaches notebook's `alpha` until the watching server lets an attachment through, each refusal
/// naming the host that is not answering.
async fn attach_until_admitted(watcher_port: u16) {
    loop {
        let frame = attach(watcher_port).await;
        if matches!(frame, TerminalServerFrame::Hello { .. }) {
            return;
        }
        assert!(
            host_unavailable(&frame).is_some(),
            "attaching on a box that woke answered {frame:?}"
        );
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

/// The host a rejection names as not answering, if `frame` is one.
fn host_unavailable(frame: &TerminalServerFrame) -> Option<&RemoteHostUnavailable> {
    match frame {
        TerminalServerFrame::Rejected {
            error: TerminalRejection::HostUnavailable(unavailable),
        } => Some(unavailable),
        _ => None,
    }
}

/// Attaches notebook's `alpha` through the watching server and returns the first frame it sends.
async fn attach(watcher_port: u16) -> TerminalServerFrame {
    let mut terminal = support::streaming::TerminalClientStream::new(
        support::open_stream(
            watcher_port,
            pb::stream_open::Request::Terminal(encode_terminal_hello(&TerminalHello {
                held_recent_files: None,
                target: TerminalTarget::Named(HostSession::remote(
                    RemoteHost::try_new("notebook".to_owned()).unwrap(),
                    SessionName::try_new("alpha".to_owned()).unwrap(),
                )),
                dimensions: TerminalDimensions::try_new(100, 30).unwrap(),
                visibility: TerminalVisibility::Hidden,
                output_cadence: None,
            })),
        )
        .await,
    );
    let frame = timeout(LISTING_WAIT_MAX, terminal.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    decode_terminal_server_frame(frame).unwrap()
}

/// Runs §true§ on §host§ through the lab's §ssh§, which gives up connecting after a second.
async fn ssh_true(lab: &NetworkLab, host: &str) -> std::process::Output {
    tokio::process::Command::new(lab.ssh_directory().join("ssh"))
        .args([
            "-o",
            "BatchMode=yes",
            "-o",
            "ConnectTimeout=1",
            host,
            "true",
        ])
        .stdin(Stdio::null())
        .output()
        .await
        .unwrap()
}

/// Starts a hermetic server on `lab_box`, listening on the box's loopback.
fn start_box_server(lab_box: &LabBox, root: &Path) -> support::ServerProcess {
    support::migrate_data_home(&root.join(".run/dev-state/data"));
    lab_box.run(|| {
        support::spawn_on_free_port(|port| {
            support::server_command(root, &[])
                .args(["--hermetic", "--port", &port.to_string()])
                .args(support::WEBTRANSPORT_PORT_EPHEMERAL_ARGS)
                .stdout(Stdio::piped())
                .spawn()
                .unwrap()
        })
    })
}

/// Answers `tailscale status --json` with `tailscale-status.json` beside it, and as a box whose
/// tailscaled does not run without it.
const WATCHER_TAILSCALE: &str = r#"#!/bin/sh
status="$(dirname "$0")/tailscale-status.json"
[ "$*" = 'status --json' ] || exit 64
if test -f "$status"; then cat "$status"; else echo 'failed to connect to local tailscaled' >&2; exit 1; fi
"#;

/// Shortens the watching server's waits so its listings and probes come within a test's patience.
const WATCHER_TIMERS: support::RemoteHostTimerDivisor = support::RemoteHostTimerDivisor(10);
/// Shortens them less, so the longest skip of `ssh` on Tailscale's word, 24 s, outlasts a check
/// that the skip holds and one that a box answering at home ends it.
const SKIPPING_WATCHER_TIMERS: support::RemoteHostTimerDivisor = support::RemoteHostTimerDivisor(5);

/// Starts a server in the lab's hub with `notebook` as its configured host, reached through the
/// lab's `ssh`, which records the arguments of each connection it tries in `bin/ssh-attempts` under
/// `root`, and
/// with a `tailscale` that reports `bin/tailscale-status.json` there.
fn start_watcher(
    lab: &NetworkLab,
    root: &Path,
    timers: support::RemoteHostTimerDivisor,
) -> support::ServerProcess {
    let executables = root.join("bin");
    std::fs::create_dir_all(&executables).unwrap();
    std::os::unix::fs::symlink("/usr/bin/true", executables.join("tmux")).unwrap();
    write_executable(&executables.join("tailscale"), WATCHER_TAILSCALE);
    write_executable(
        &executables.join("ssh"),
        &format!(
            "#!/bin/sh\n[ \"$1\" = -G ] || printf '%s\\n' \"$*\" >> \"$(dirname \"$0\")/ssh-attempts\"\nexec '{}' \"$@\"\n",
            lab.ssh_directory().join("ssh").display()
        ),
    );
    let configuration = root.join("config.toml");
    std::fs::write(
        &configuration,
        format!(
            "[remote]\nname = \"{}\"\nhosts = [\"notebook\"]\n",
            support::HOST_NAME
        ),
    )
    .unwrap();
    support::migrate_data_home(&root.join("xdg-data"));
    support::spawn_on_free_port(|port| {
        support::server_command(root, &[&executables])
            .args([
                "--port",
                &port.to_string(),
                "--interface",
                "127.0.0.1",
                "--mux",
                "tmux",
            ])
            .args(support::WEBTRANSPORT_PORT_EPHEMERAL_ARGS)
            .args(timers.server_args())
            .env("MIMUX_CONFIG", &configuration)
            .stdout(Stdio::piped())
            .spawn()
            .unwrap()
    })
}

async fn refresh(channel: &support::Channel) {
    TerminalSessionServiceClient::new(channel.clone())
        .refresh_remote_hosts(pb::RefreshRemoteHostsRequest {})
        .await
        .unwrap();
}

/// Waits for the watching server to list `notebook` as `accepts` does, returning the host.
async fn wait_for_listing(
    channel: &support::Channel,
    accepts: impl Fn(&Listing) -> bool,
) -> pb::RemoteHostSessions {
    wait_for_listing_with(channel, |host| host.listing.as_ref().is_some_and(&accepts)).await
}

/// Waits for the watching server to hold `notebook` as `accepts` does, returning the host.
async fn wait_for_listing_with(
    channel: &support::Channel,
    accepts: impl Fn(&pb::RemoteHostSessions) -> bool,
) -> pb::RemoteHostSessions {
    let mut sessions = TerminalSessionServiceClient::new(channel.clone());
    let mut last = None;
    let found = timeout(LISTING_WAIT_MAX, async {
        loop {
            let response = sessions
                .list_terminal_sessions(pb::ListTerminalSessionsRequest {})
                .await
                .unwrap()
                .into_inner();
            last = response
                .remote_hosts
                .into_iter()
                .find(|host| host.host == "notebook");
            if let Some(host) = last.as_ref().filter(|host| accepts(host)) {
                return host.clone();
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await;
    assert!(
        found.is_ok(),
        "the watching server listed notebook as {last:?}"
    );
    found.unwrap()
}

fn origin(address: SocketAddr) -> String {
    format!("http://{address}")
}

fn write_executable(path: &Path, content: &str) {
    std::fs::write(path, content).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}
