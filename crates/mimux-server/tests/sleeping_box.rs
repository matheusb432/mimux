#![cfg(target_os = "linux")]
#![allow(clippy::unwrap_used, reason = "unwrap can be used in test setup")]

//! Puts a configured host to sleep in the [network lab](crate::support::network_lab) and checks
//! that every path to it goes silent, then answers again once it resumes, that a server watching
//! it refuses its tabs and sessions at once while it sleeps, and that the watching server tells a
//! sleeping box, from its local network probe and from Tailscale, apart from one whose Mimux
//! stopped, without listing it over `ssh` while Tailscale holds the box as gone, even after the
//! watching server restarted while the box slept, and that a box Tailscale keeps listing online
//! reads as asleep, dated from this box's last handshake with it, once it answers no ping, and is
//! listed again once it answers one. A box that wakes
//! after the watching server backed off to its longest wait is listed again, and its tabs
//! admitted, within its shortest wait of answering, and the watching server logs its going and its
//! return once each. A box whose logind says it goes to sleep tells the watching server through
//! replication, which lists it as gone to sleep for the reason it gave at once, holds it without
//! `ssh` attempts while it sleeps, and admits its tabs within seconds of the box announcing it
//! woke; the box's own clients get a notice before their connection closes, and logind waits for
//! the box no longer than the bound on its announcement. Until it suspends, the box stays listed as
//! gone to sleep whatever it answers, and one that stayed awake is listed again once its answers
//! count. A box that wakes while the watching
//! server waits out a retry of its records pulls the watching server's records, which has the
//! watching server try it at once.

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
    fake_logind::{FakeIdleMonitor, FakeLogind},
    network_lab::{LabBox, NetworkLab},
    streaming::StreamConnection,
};

/// Answers as the sleeping box's Mimux does over `ssh`: it lists one session, relays it with the
/// frames in `relay-frames` beside it, and its activity stream fails as a stopped server's does.
/// While `stopped` exists beside it, every command fails as one whose server does not run. A
/// listing that finds `listing-held` there makes `listing-waits` and waits until it is gone, then
/// fails as `stopped` has it when it held that word; a relay that finds `relay-held` waits the same
/// way, making `relay-waits`, then ends as `ssh` does when the host refuses its key. Each waits 20
/// s at most. It counts each listing in `listings`, and while `listing-repeats` exists a listing
/// asked to repeat lists again for each line of its input, as a Mimux that keeps its listing does.
const BOX_MIMUX: &str = r#"#!/bin/sh
if test -f "$(dirname "$0")/stopped"; then echo 'mimux: the server is not running' >&2; exit 5; fi
directory=$(dirname "$0")
wait_while_held() {
  : > "$directory/$1-waits"
  waits=0
  while test -f "$directory/$1-held" && [ "$waits" -lt 400 ]; do sleep 0.05; waits=$((waits + 1)); done
}
case "$*" in
  "terminal relay")
    if test -f "$directory/relay-held"; then
      wait_while_held relay
      echo 'notebook: Permission denied (publickey).' >&2; exit 255
    fi
    cat "$(dirname "$0")/relay-frames"; cat > /dev/null ;;
  "terminal list --json") printf '["alpha"]' ;;
  "terminal panes --json")
    list_panes() {
      if test -f "$directory/stopped"; then echo 'mimux: the server is not running' >&2; exit 5; fi
      if test -f "$directory/listing-held"; then
        answer=$(cat "$directory/listing-held")
        wait_while_held listing
        if [ "$answer" = stopped ]; then echo 'mimux: the server is not running' >&2; exit 5; fi
      fi
      printf 'listing\n' >> "$directory/listings"
      printf '[{"session_name":"alpha","panes":[{"pane_id":"%%1","active":true,"foreground_command":"zsh","title":null}]}]\n'
    }
    if [ "$MIMUX_TERMINAL_PANES_REPEAT" = 1 ] && test -f "$directory/listing-repeats"; then
      while read -r request; do list_panes; done
    else
      list_panes
    fi ;;
  "terminal activity watch"*) echo 'mimux: the server is not running' >&2; exit 5 ;;
  "workspace watch") exec bash "$(dirname "$0")/watch-relay.bash" ;;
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
        &support::stream_origin(notebook_https),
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
        StreamConnection::connect(paused_bootstrap, &support::stream_origin(notebook_https)),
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
        &support::stream_origin(notebook_https),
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

#[tokio::test(flavor = "multi_thread")]
async fn a_listing_kept_on_a_box_fails_once_it_pauses_and_is_kept_again_once_it_resumes() {
    let Some(mut lab) = NetworkLab::enter(
        "sleeping_box::a_listing_kept_on_a_box_fails_once_it_pauses_and_is_kept_again_once_it_resumes",
    ) else {
        return;
    };
    let notebook = lab.add_box("notebook");
    write_executable(&notebook.login_directory().join("mimux"), BOX_MIMUX);
    std::fs::write(notebook.login_directory().join("listing-repeats"), "").unwrap();
    let watcher_root = tempfile::tempdir().unwrap();
    let executables = watcher_root.path().join("bin");
    let watcher = start_watcher(&lab, watcher_root.path(), WATCHER_TIMERS);
    let watcher_channel = support::connect(watcher.port()).await;
    let running = |listing: &Listing| matches!(listing, Listing::Running(running) if running.session_names == ["alpha"]);
    wait_for_listing(&watcher_channel, running).await;
    let connections = listing_attempts(&executables);
    list_twice_more(&watcher_channel, &notebook).await;
    assert_eq!(
        listing_attempts(&executables),
        connections,
        "listings of a box that answers ask the command it keeps running"
    );

    notebook.pause();
    refresh(&watcher_channel).await;
    wait_for_listing(&watcher_channel, |listing| {
        matches!(listing, Listing::Unreachable(_))
    })
    .await;

    notebook.resume();
    refresh(&watcher_channel).await;
    wait_for_listing(&watcher_channel, running).await;
    let connections = listing_attempts(&executables);
    list_twice_more(&watcher_channel, &notebook).await;
    assert_eq!(
        listing_attempts(&executables),
        connections,
        "listings of a box that resumed ask the command it keeps running since"
    );
}

/// Has the watching server list notebook twice more, each counted by notebook's Mimux.
async fn list_twice_more(watcher: &support::Channel, notebook: &LabBox) {
    let listings = || {
        std::fs::read_to_string(notebook.login_directory().join("listings"))
            .unwrap_or_default()
            .lines()
            .count()
    };
    for _ in 0..2 {
        let listed = listings();
        refresh(watcher).await;
        let counted = timeout(LISTING_WAIT_MAX, async {
            while listings() == listed {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        })
        .await;
        assert!(counted.is_ok(), "notebook's Mimux was not asked to list");
    }
}

/// Bounds a refusal the watching server decides from its own listing, far below the 10 s connect
/// timeout of the `ssh` that relays a terminal.
const REFUSAL_WAIT_MAX: Duration = Duration::from_secs(3);

/// Bounds how long a tab on a box that went silent stays attached: its relay's `ssh` gives up
/// about 15 s after the box last answered, where other connections allow about 90 s.
const RELAY_SILENCE_WAIT_MAX: Duration = Duration::from_secs(30);

#[tokio::test(flavor = "multi_thread")]
async fn a_tab_on_a_box_that_goes_silent_ends_within_its_relay_bound_and_is_refused_after() {
    let Some(mut lab) = NetworkLab::enter(
        "sleeping_box::a_tab_on_a_box_that_goes_silent_ends_within_its_relay_bound_and_is_refused_after",
    ) else {
        return;
    };
    let notebook = lab.add_box("notebook");
    write_executable(&notebook.login_directory().join("mimux"), BOX_MIMUX);
    crate::remote_hosts::write_relay_frames(notebook.login_directory());
    let watcher_root = tempfile::tempdir().unwrap();
    let watcher = start_watcher(
        &lab,
        watcher_root.path(),
        support::RemoteHostTimerDivisor::WHOLE,
    );
    let watcher_channel = support::connect(watcher.port()).await;
    wait_for_listing(&watcher_channel, |listing| {
        matches!(listing, Listing::Running(running) if running.session_names == ["alpha"])
    })
    .await;
    let mut terminal = open_attachment(watcher.port()).await;
    let hello = timeout(LISTING_WAIT_MAX, terminal.next()).await.unwrap();
    assert!(
        matches!(
            hello.map(|frame| decode_terminal_server_frame(frame.unwrap()).unwrap()),
            Some(TerminalServerFrame::Hello { .. })
        ),
        "an awake box's session attaches"
    );

    notebook.pause();
    let paused_at = Instant::now();
    let ended = timeout(RELAY_SILENCE_WAIT_MAX, async {
        while let Some(Ok(frame)) = terminal.next().await {
            assert_ne!(
                decode_terminal_server_frame(frame).unwrap(),
                TerminalServerFrame::Ended,
                "the session of a box that went silent did not end"
            );
        }
    })
    .await;
    assert!(
        ended.is_ok(),
        "a tab on a silent box stayed attached for {RELAY_SILENCE_WAIT_MAX:?}"
    );
    println!(
        "a tab on a box that went silent ended after {:?}",
        paused_at.elapsed()
    );
    let started = Instant::now();
    let refused = attach(watcher.port()).await;
    assert!(
        host_unavailable(&refused).is_some(),
        "attaching after the relay lost its box answered {refused:?}"
    );
    assert!(
        started.elapsed() < REFUSAL_WAIT_MAX,
        "attaching after the relay lost its box was refused after {:?}",
        started.elapsed()
    );
    notebook.resume();
}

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

#[tokio::test(flavor = "multi_thread")]
async fn a_box_tailscale_keeps_listing_online_reads_as_asleep_since_its_last_handshake_when_it_answers_no_ping()
 {
    let Some(mut lab) = NetworkLab::enter(
        "sleeping_box::a_box_tailscale_keeps_listing_online_reads_as_asleep_since_its_last_handshake_when_it_answers_no_ping",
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
    std::fs::create_dir_all(&executables).unwrap();
    std::fs::write(
        executables.join("tailscale-ping-box"),
        notebook.address().to_string(),
    )
    .unwrap();
    // The box went to sleep before the watching server started, so it never reached it, and
    // Tailscale still lists it online, with this box's last handshake as it went and a last sight
    // left from an earlier time it went offline.
    notebook.pause();
    let last_handshake = jiff::Timestamp::now() - jiff::SignedDuration::from_mins(30);
    let last_seen = last_handshake - jiff::SignedDuration::from_hours(5);
    tailnet.report_online_through_the_relay(&last_seen.to_string(), &last_handshake.to_string());
    let watcher = start_watcher(&lab, watcher_root.path(), SKIPPING_WATCHER_TIMERS);
    let watcher_channel = support::connect(watcher.port()).await;

    // Two listings time out, each followed by a ping without a reply, a ping spacing apart.
    let asleep = wait_for_listing_within(&watcher_channel, LISTING_WAIT_MAX * 2, |host| {
        cause_is(host, pb::RemoteHostUnavailableCause::AsleepOrOff)
    })
    .await;
    let connection = asleep.connection.unwrap();
    assert_eq!(connection.last_seen_unix_millis, None);
    assert_eq!(
        connection.unavailable_since_unix_millis,
        Some(last_handshake.as_millisecond()),
        "the outage is not dated from the last handshake with notebook"
    );
    let pings = std::fs::read_to_string(executables.join("tailscale-pings")).unwrap();
    assert!(
        pings.lines().all(|ping| ping.ends_with(" 100.64.0.9")),
        "{pings}"
    );

    // Woken, the box answers the next ping, which has the watching server list it again before
    // the skip, which began after the box read as asleep, would have tried it anyway.
    notebook.resume();
    let resumed = Instant::now();
    wait_for_listing(&watcher_channel, |listing| {
        matches!(listing, Listing::Running(running) if running.session_names == ["alpha"])
    })
    .await;
    let skip_max = SKIPPING_WATCHER_TIMERS.divide(Duration::from_mins(2));
    assert!(
        resumed.elapsed() < skip_max,
        "a box that answered its ping was listed {:?} after it woke",
        resumed.elapsed()
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_watcher_restarted_while_a_box_sleeps_probes_it_at_home_and_lists_it_once_it_wakes() {
    let Some(mut lab) = NetworkLab::enter(
        "sleeping_box::a_watcher_restarted_while_a_box_sleeps_probes_it_at_home_and_lists_it_once_it_wakes",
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
    let mut watcher = start_watcher(&lab, watcher_root.path(), SKIPPING_WATCHER_TIMERS);
    let watcher_channel = support::connect(watcher.port()).await;
    wait_for_listing(&watcher_channel, |listing| {
        matches!(listing, Listing::Running(running) if running.session_names == ["alpha"])
    })
    .await;
    let kept = watcher_root
        .path()
        .join("xdg-state/mimux/remote-host-home-addresses.json");
    let saved = timeout(LISTING_WAIT_MAX, async {
        while !std::fs::read_to_string(&kept)
            .is_ok_and(|saved| saved.contains(&notebook.address().to_string()))
        {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await;
    assert!(
        saved.is_ok(),
        "the watcher kept no home address of notebook"
    );
    watcher.stop();

    // The box sleeps while the watching server is down, and Tailscale holds it as gone when the
    // server starts again, so only the address it kept says where the box is at home.
    notebook.pause();
    tailnet.report(false, &jiff::Timestamp::now().to_string());
    let watcher = start_watcher(&lab, watcher_root.path(), SKIPPING_WATCHER_TIMERS);
    let watcher_channel = support::connect(watcher.port()).await;
    wait_for_cause(
        &watcher_channel,
        pb::RemoteHostUnavailableCause::AsleepOrOff,
    )
    .await;

    notebook.resume();
    let resumed = Instant::now();
    wait_for_listing(&watcher_channel, |listing| {
        matches!(listing, Listing::Running(running) if running.session_names == ["alpha"])
    })
    .await;
    assert!(
        resumed.elapsed() < Duration::from_secs(12),
        "a box that answered at home was listed {:?} after it woke, as if the watcher had \
         forgotten where it is",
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

/// Hands each `mimux workspace watch` that reaches notebook over `ssh` to the relay inside it, as
/// notebook's own `mimux` reaches its server, sending the cursor its environment names first and
/// the machine that acknowledges presence.
const WATCH_RELAY: &str = r#"
root=$(dirname "$0")
exec 3<>"/dev/tcp/127.0.0.1/$(cat "$root/watch-relay-port")"
printf '%s %s\n' "$MIMUX_WORKSPACE_WATCH_CURSOR" "$MIMUX_WORKSPACE_WATCH_ACKNOWLEDGES_AS" >&3
cat <&0 >&3 &
exec cat <&3
"#;

/// The announcement must list the box as gone within this of logind's word, far below the 10 s
/// connect timeout of the `ssh` that would otherwise find it gone.
const ANNOUNCED_LISTING_MAX: Duration = Duration::from_secs(3);
/// A tab on a box that announced it woke must be admitted within this, well before the watching
/// server would try the box again by itself.
const WAKE_ADMISSION_MAX: Duration = Duration::from_secs(3);
/// How long the box sleeps.
const ANNOUNCED_SLEEP: Duration = Duration::from_secs(4);

#[tokio::test(flavor = "multi_thread")]
async fn a_box_that_announces_sleep_is_listed_asleep_at_once_left_untried_and_back_once_it_wakes() {
    let Some(mut lab) = NetworkLab::enter(
        "sleeping_box::a_box_that_announces_sleep_is_listed_asleep_at_once_left_untried_and_back_once_it_wakes",
    ) else {
        return;
    };
    let notebook = lab.add_box("notebook");
    let mut announcing = AnnouncingBox::start(&notebook, &[]).await;
    let machine_held = announcing.logind.delay_inhibitor().await;
    assert_eq!(
        (
            machine_held.what.as_str(),
            machine_held.who.as_str(),
            machine_held.why.as_str()
        ),
        ("sleep:shutdown", "mimux", "telling the other boxes")
    );
    let notebook_https = notebook.socket_address(announcing.server.port());
    let logind = &mut announcing.logind;

    let watcher_root = tempfile::tempdir().unwrap();
    join_notebook(watcher_root.path(), announcing.root.path()).await;
    let watcher = start_watcher(&lab, watcher_root.path(), WATCHER_TIMERS);
    let watcher_channel = support::connect(watcher.port()).await;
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
    wait_until_replicating(&watcher_channel, "notebook").await;
    let (listed_after, held_for) =
        go_to_sleep(notebook_https, logind, machine_held, &mut hosts).await;

    let executables = watcher_root.path().join("bin");
    let attempts = listing_attempts(&executables);
    notebook.pause();
    keep_listing_sessions(&watcher_channel, ANNOUNCED_SLEEP).await;
    assert_eq!(
        listing_attempts(&executables),
        attempts,
        "the watching server tried listing a box that announced it went to sleep"
    );
    notebook.resume();
    logind.prepare_for_sleep(false).await;
    let machine_held_again = logind.delay_inhibitor().await;
    let woke = Instant::now();
    let answering = notebook_where(&mut hosts, |host| {
        matches!(host.listing, Some(Listing::Running(_)))
    })
    .await;
    let listed_again_after = woke.elapsed();
    assert!(
        matches!(
            attach(watcher.port()).await,
            TerminalServerFrame::Hello { .. }
        ),
        "the watching server refused a tab on a box it lists as answering"
    );
    let admitted_after = woke.elapsed();
    println!(
        "notebook announced it went to sleep; listed asleep after {listed_after:?}, logind held \
         {held_for:?}; it announced it woke: listed answering after {listed_again_after:?}, tab \
         admitted after {admitted_after:?}"
    );
    assert!(
        admitted_after < WAKE_ADMISSION_MAX,
        "a tab on a box that announced it woke was admitted after {admitted_after:?}"
    );
    let sleep = answering.connection.unwrap().last_sleep.unwrap();
    assert!(
        sleep
            .woke_at_unix_millis
            .is_some_and(|woke_at| woke_at >= sleep.slept_at_unix_millis),
        "{sleep:?}"
    );
    assert_eq!(
        machine_held_again.mode, "delay",
        "notebook holds its sleep for the next announcement"
    );

    assert_eq!(
        notebook_messages(watcher_root.path(), "remote host announced"),
        [
            "remote host announced it goes down",
            "remote host announced it woke"
        ],
        "the watching server's log under {}",
        watcher_root.path().display()
    );
}

/// Halves the watching server's waits, so it takes an answer as saying nothing of a box's return
/// for 5 s after the box announced it goes down.
const GOING_DOWN_WATCHER_TIMERS: support::RemoteHostTimerDivisor =
    support::RemoteHostTimerDivisor(2);
/// How long the watching server takes an answer as saying nothing of the box's return, halved.
const GOING_DOWN_IGNORED_DURATION: Duration = Duration::from_secs(5);
/// How long a box that announced its sleep goes on answering, longer than any attempt that a
/// request or an answer brings within the watching server's halved spacing.
const STILL_ANSWERING: Duration = Duration::from_millis(2_500);
/// How soon after answers count again a box that answers must be listed.
const LISTED_ONCE_COUNTED_MAX: Duration = Duration::from_secs(3);

#[tokio::test(flavor = "multi_thread")]
async fn a_box_that_announced_its_sleep_stays_listed_asleep_while_it_still_answers() {
    let Some(mut lab) = NetworkLab::enter(
        "sleeping_box::a_box_that_announced_its_sleep_stays_listed_asleep_while_it_still_answers",
    ) else {
        return;
    };
    let notebook = lab.add_box("notebook");
    let mut announcing = AnnouncingBox::start(&notebook, &[]).await;
    let notebook_https = notebook.socket_address(announcing.server.port());
    let machine_held = announcing.logind.delay_inhibitor().await;
    let watcher_root = tempfile::tempdir().unwrap();
    let (watcher, watcher_channel, mut hosts) =
        watch_announcing_box(&lab, watcher_root.path(), &announcing).await;
    go_to_sleep(notebook_https, &announcing.logind, machine_held, &mut hosts).await;

    // A phone's terminal on notebook ends with the announcement and reopens, and its user retries.
    refuse_tab_for_sleep(watcher.port()).await;
    refresh(&watcher_channel).await;
    stay_asleep(&watcher_channel, STILL_ANSWERING).await;
    notebook.pause();
    stay_asleep(&watcher_channel, GOING_DOWN_IGNORED_DURATION).await;

    notebook.resume();
    announcing.logind.prepare_for_sleep(false).await;
    let machine_held_again = announcing.logind.delay_inhibitor().await;
    notebook_where(&mut hosts, |host| {
        matches!(host.listing, Some(Listing::Running(_)))
    })
    .await;
    wait_until_replicating(&watcher_channel, "notebook").await;
    go_to_sleep(
        notebook_https,
        &announcing.logind,
        machine_held_again,
        &mut hosts,
    )
    .await;
    refuse_tab_for_sleep(watcher.port()).await;
    stay_asleep(&watcher_channel, STILL_ANSWERING).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_box_that_announced_its_sleep_stays_listed_asleep_while_its_machine_answers_at_home() {
    let Some(mut lab) = NetworkLab::enter(
        "sleeping_box::a_box_that_announced_its_sleep_stays_listed_asleep_while_its_machine_answers_at_home",
    ) else {
        return;
    };
    let notebook = lab.add_box("notebook");
    let mut announcing = AnnouncingBox::start(&notebook, &[]).await;
    let machine_held = announcing.logind.delay_inhibitor().await;
    let watcher_root = tempfile::tempdir().unwrap();
    TailnetReport {
        status: watcher_root.path().join("bin/tailscale-status.json"),
        lan_address: notebook.address(),
    }
    .report(true, "0001-01-01T00:00:00Z");
    let (_watcher, watcher_channel, mut hosts) =
        watch_announcing_box(&lab, watcher_root.path(), &announcing).await;
    go_to_sleep(
        notebook.socket_address(announcing.server.port()),
        &announcing.logind,
        machine_held,
        &mut hosts,
    )
    .await;

    // Each of these session lists asks for a listing, which probes the machine at home.
    stay_asleep(&watcher_channel, STILL_ANSWERING).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_scan_under_way_as_a_box_announces_its_sleep_keeps_it_listed_asleep() {
    let Some(mut lab) = NetworkLab::enter(
        "sleeping_box::a_scan_under_way_as_a_box_announces_its_sleep_keeps_it_listed_asleep",
    ) else {
        return;
    };
    let notebook = lab.add_box("notebook");
    let mut announcing = AnnouncingBox::start(&notebook, &[]).await;
    let notebook_https = notebook.socket_address(announcing.server.port());
    let watcher_root = tempfile::tempdir().unwrap();
    let (_watcher, watcher_channel, mut hosts) =
        watch_announcing_box(&lab, watcher_root.path(), &announcing).await;

    for answer in ["running", "stopped"] {
        wait_until_replicating(&watcher_channel, "notebook").await;
        let machine_held = announcing.logind.delay_inhibitor().await;
        let held = HeldCommand::hold(notebook.login_directory(), "listing", answer);
        refresh(&watcher_channel).await;
        held.wait_until_it_waits().await;
        go_to_sleep(notebook_https, &announcing.logind, machine_held, &mut hosts).await;
        held.release();
        stay_asleep(&watcher_channel, STILL_ANSWERING).await;

        announcing.logind.prepare_for_sleep(false).await;
        notebook_where(&mut hosts, |host| {
            matches!(host.listing, Some(Listing::Running(_)))
        })
        .await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_tab_opening_as_a_box_announces_its_sleep_that_fails_long_after_keeps_it_listed_asleep() {
    let Some(mut lab) = NetworkLab::enter(
        "sleeping_box::a_tab_opening_as_a_box_announces_its_sleep_that_fails_long_after_keeps_it_listed_asleep",
    ) else {
        return;
    };
    let notebook = lab.add_box("notebook");
    let mut announcing = AnnouncingBox::start(&notebook, &[]).await;
    let machine_held = announcing.logind.delay_inhibitor().await;
    let watcher_root = tempfile::tempdir().unwrap();
    let (watcher, watcher_channel, mut hosts) =
        watch_announcing_box(&lab, watcher_root.path(), &announcing).await;
    let held = HeldCommand::hold(notebook.login_directory(), "relay", "");
    let watcher_port = watcher.port();
    let opening = tokio::spawn(async move { attach(watcher_port).await });
    held.wait_until_it_waits().await;
    go_to_sleep(
        notebook.socket_address(announcing.server.port()),
        &announcing.logind,
        machine_held,
        &mut hosts,
    )
    .await;
    stay_asleep(
        &watcher_channel,
        GOING_DOWN_IGNORED_DURATION + Duration::from_secs(1),
    )
    .await;

    held.release();
    let frame = opening.await.unwrap();
    assert!(
        refused_for_sleep(&frame),
        "a tab that began opening before notebook announced its sleep ended with {frame:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_box_that_announced_its_sleep_but_stayed_awake_is_listed_once_its_answers_count() {
    let Some(mut lab) = NetworkLab::enter(
        "sleeping_box::a_box_that_announced_its_sleep_but_stayed_awake_is_listed_once_its_answers_count",
    ) else {
        return;
    };
    let notebook = lab.add_box("notebook");
    let mut announcing = AnnouncingBox::start(&notebook, &[]).await;
    let machine_held = announcing.logind.delay_inhibitor().await;
    let watcher_root = tempfile::tempdir().unwrap();
    let (watcher, _watcher_channel, mut hosts) =
        watch_announcing_box(&lab, watcher_root.path(), &announcing).await;
    go_to_sleep(
        notebook.socket_address(announcing.server.port()),
        &announcing.logind,
        machine_held,
        &mut hosts,
    )
    .await;
    let asleep = Instant::now();

    refuse_tab_for_sleep(watcher.port()).await;
    notebook_where(&mut hosts, |host| {
        matches!(host.listing, Some(Listing::Running(_)))
    })
    .await;
    let listed_after = asleep.elapsed();
    println!(
        "notebook announced its sleep, stayed awake, and was listed answering after {listed_after:?}"
    );
    assert!(
        listed_after < GOING_DOWN_IGNORED_DURATION + LISTED_ONCE_COUNTED_MAX,
        "the attempt a refused tab asked for listed notebook {listed_after:?} after it announced \
         its sleep"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_box_whose_wake_announcement_is_lost_is_listed_within_seconds_of_a_tab_opening() {
    let Some(mut lab) = NetworkLab::enter(
        "sleeping_box::a_box_whose_wake_announcement_is_lost_is_listed_within_seconds_of_a_tab_opening",
    ) else {
        return;
    };
    let notebook = lab.add_box("notebook");
    let mut announcing = AnnouncingBox::start(&notebook, &[]).await;
    let machine_held = announcing.logind.delay_inhibitor().await;
    let watcher_root = tempfile::tempdir().unwrap();
    let (watcher, watcher_channel, mut hosts) =
        watch_announcing_box(&lab, watcher_root.path(), &announcing).await;
    go_to_sleep(
        notebook.socket_address(announcing.server.port()),
        &announcing.logind,
        machine_held,
        &mut hosts,
    )
    .await;
    notebook.pause();
    stay_asleep(&watcher_channel, GOING_DOWN_IGNORED_DURATION * 2).await;

    notebook.resume();
    let woke = Instant::now();
    attach_until_admitted(watcher.port()).await;
    let admitted_after = woke.elapsed();
    println!("notebook woke without announcing it; its tab was admitted after {admitted_after:?}");
    assert!(
        admitted_after < LISTED_ONCE_COUNTED_MAX,
        "a tab on a box whose wake announcement was lost was admitted after {admitted_after:?}"
    );
}

/// Starts a server that watches and replicates `announcing`, whose `ssh` gives up connecting after
/// 2 s, and follows its hosts once it lists notebook.
async fn watch_announcing_box(
    lab: &NetworkLab,
    watcher_root: &Path,
    announcing: &AnnouncingBox,
) -> (
    support::ServerProcess,
    support::Channel,
    support::streaming::ClientStream,
) {
    join_notebook(watcher_root, announcing.root.path()).await;
    let watcher = start_watcher_with_ssh_options(
        lab,
        watcher_root,
        GOING_DOWN_WATCHER_TIMERS,
        &QUICK_GIVING_UP_SSH_OPTIONS,
    );
    let channel = support::connect(watcher.port()).await;
    let mut hosts = support::open_stream(
        watcher.port(),
        pb::stream_open::Request::RemoteHosts(pb::WatchRemoteHostsRequest {
            held_fingerprint: None,
        }),
    )
    .await;
    notebook_where(&mut hosts, |host| {
        matches!(host.listing, Some(Listing::Running(_)))
    })
    .await;
    wait_until_replicating(&channel, "notebook").await;
    (watcher, channel, hosts)
}

/// Opens a tab on notebook, which the watching server must refuse because notebook went to sleep.
async fn refuse_tab_for_sleep(watcher_port: u16) {
    let frame = attach(watcher_port).await;
    assert!(
        refused_for_sleep(&frame),
        "attaching on a box that announced its sleep answered {frame:?}"
    );
}

/// Whether `frame` refuses a tab on notebook because it announced its sleep.
fn refused_for_sleep(frame: &TerminalServerFrame) -> bool {
    host_unavailable(frame).is_some_and(|unavailable| {
        matches!(
            unavailable.cause(),
            mimux_models::RemoteHostUnavailableCause::WentToSleep { .. }
        )
    })
}

/// A command of notebook's Mimux that waits, once the watching server runs it, until released.
struct HeldCommand {
    held: std::path::PathBuf,
    waits: std::path::PathBuf,
}

impl HeldCommand {
    /// Has the next `command` that reaches `login_directory`'s Mimux wait, then end as `answer`
    /// says.
    fn hold(login_directory: &Path, command: &str, answer: &str) -> Self {
        let held = login_directory.join(format!("{command}-held"));
        std::fs::write(&held, answer).unwrap();
        let waits = login_directory.join(format!("{command}-waits"));
        Self { held, waits }
    }

    async fn wait_until_it_waits(&self) {
        let waiting = timeout(LISTING_WAIT_MAX, async {
            while !self.waits.exists() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await;
        assert!(
            waiting.is_ok(),
            "the watching server never ran the command to hold at {}",
            self.held.display()
        );
    }

    fn release(self) {
        std::fs::remove_file(&self.held).unwrap();
        std::fs::remove_file(&self.waits).unwrap();
    }
}

/// Lists the watching server's sessions every so often for `duration`, each list asking it to list
/// the hosts again and showing notebook as gone to sleep.
async fn stay_asleep(channel: &support::Channel, duration: Duration) {
    let mut sessions = TerminalSessionServiceClient::new(channel.clone());
    let started = Instant::now();
    while started.elapsed() < duration {
        let listed = sessions
            .list_terminal_sessions(pb::ListTerminalSessionsRequest {})
            .await
            .unwrap()
            .into_inner()
            .remote_hosts;
        let notebook = listed.iter().find(|host| host.host == "notebook").unwrap();
        assert!(
            cause_is(notebook, pb::RemoteHostUnavailableCause::WentToSleep),
            "{:?} after notebook announced its sleep it is listed as {notebook:?}",
            started.elapsed()
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// Has the watching server's `ssh` give up connecting after 2 s rather than 10 s, so its
/// replication of a sleeping box backs off to an 8 s delay within a short sleep.
const QUICK_GIVING_UP_SSH_OPTIONS: [&str; 2] = ["-o", "ConnectTimeout=2"];
/// A box that woke while the watching server waits out a retry of its records must be listed
/// answering, and its tabs admitted, within this of its network returning, far below the 8 s delay
/// the watching server waits out by then.
const LONG_SLEEP_WAKE_ADMISSION_MAX: Duration = Duration::from_secs(3);
/// Answers as `ssh` on notebook does for the peer it pulls records from: a `mimux workspace watch`
/// goes to the relay at the address in `peer-relay-address` beside it, sending the cursor first, as
/// a box that predates presence acknowledgements, and every other command finds the peer silent.
const PEER_SSH: &str = r#"#!/bin/bash
case "$*" in
  *"'mimux' 'workspace' 'watch'") ;;
  *) echo 'ssh: connect to host port 22: Connection timed out' >&2; exit 255 ;;
esac
cursor=$(printf '%s\n' "$*" | sed -n "s/.*'MIMUX_WORKSPACE_WATCH_CURSOR=\([^']*\)'.*/\1/p")
exec 3<>"/dev/tcp/$(cat "$(dirname "$0")/peer-relay-address")"
printf '%s\n' "$cursor" >&3
exec cat <&3
"#;

#[tokio::test(flavor = "multi_thread")]
async fn a_box_that_wakes_while_the_watcher_waits_to_retry_it_is_back_within_seconds() {
    let Some(mut lab) = NetworkLab::enter(
        "sleeping_box::a_box_that_wakes_while_the_watcher_waits_to_retry_it_is_back_within_seconds",
    ) else {
        return;
    };
    let notebook = lab.add_box("notebook");
    let mut announcing = AnnouncingBox::start(&notebook, &[support::HOST_NAME]).await;
    let machine_held = announcing.logind.delay_inhibitor().await;
    let notebook_https = notebook.socket_address(announcing.server.port());

    let watcher_root = tempfile::tempdir().unwrap();
    join_notebook(watcher_root.path(), announcing.root.path()).await;
    let watcher = start_watcher_with_ssh_options(
        &lab,
        watcher_root.path(),
        SKIPPING_WATCHER_TIMERS,
        &QUICK_GIVING_UP_SSH_OPTIONS,
    );
    let _relay = relay_peer_watches(&notebook, announcing.root.path(), watcher.port()).await;
    let notebook_channel = support::connect_at(notebook_https).await;
    join_watcher(announcing.root.path(), &notebook_channel).await;
    let watcher_channel = support::connect(watcher.port()).await;
    let mut hosts = support::open_stream(
        watcher.port(),
        pb::stream_open::Request::RemoteHosts(pb::WatchRemoteHostsRequest {
            held_fingerprint: None,
        }),
    )
    .await;
    notebook_where(&mut hosts, |host| {
        matches!(host.listing, Some(Listing::Running(_)))
    })
    .await;
    wait_until_replicating(&watcher_channel, "notebook").await;
    wait_until_replicating(&notebook_channel, support::HOST_NAME).await;
    go_to_sleep(notebook_https, &announcing.logind, machine_held, &mut hosts).await;

    let executables = watcher_root.path().join("bin");
    let pulls_before_sleep = workspace_watch_attempts(&executables);
    notebook.pause();
    // Going down ended the stream; the watching server tries again after 2 s and 4 s, each try
    // giving up connecting after 2 s, and then waits 8 s.
    wait_for_workspace_watch_attempts(&executables, pulls_before_sleep + 2).await;
    tokio::time::sleep(Duration::from_millis(2_500)).await;
    let asleep_for = notebook.pause_state().unwrap().elapsed();
    notebook.resume();
    let returned = Instant::now();
    announcing.logind.prepare_for_sleep(false).await;
    notebook_where(&mut hosts, |host| {
        matches!(host.listing, Some(Listing::Running(_)))
    })
    .await;
    let listed_again_after = returned.elapsed();
    assert!(
        matches!(
            attach(watcher.port()).await,
            TerminalServerFrame::Hello { .. }
        ),
        "the watching server refused a tab on a box it lists as answering"
    );
    let admitted_after = returned.elapsed();
    println!(
        "notebook slept {asleep_for:?} while the watching server backed off retrying its \
         records; once its network returned and it announced it woke, it was listed answering \
         after {listed_again_after:?} and its tab admitted after {admitted_after:?}"
    );
    assert!(
        admitted_after < LONG_SLEEP_WAKE_ADMISSION_MAX,
        "a tab on a box that woke while the watching server waited to retry it was admitted after \
         {admitted_after:?}"
    );
    assert_eq!(
        notebook_messages(watcher_root.path(), "remote host announced"),
        [
            "remote host announced it goes down",
            "remote host announced it woke"
        ],
        "the watching server's log under {}",
        watcher_root.path().display()
    );
}

/// How many times the watching server tried pulling notebook's records.
fn workspace_watch_attempts(executables: &Path) -> usize {
    std::fs::read_to_string(executables.join("ssh-attempts"))
        .unwrap_or_default()
        .lines()
        .filter(|command| command.contains("'mimux' 'workspace' 'watch'"))
        .count()
}

/// Waits until the watching server tried pulling notebook's records `attempts` times.
async fn wait_for_workspace_watch_attempts(executables: &Path, attempts: usize) {
    let tried = timeout(Duration::from_secs(30), async {
        while workspace_watch_attempts(executables) < attempts {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await;
    assert!(
        tried.is_ok(),
        "the watching server tried pulling notebook's records {} times, not {attempts}",
        workspace_watch_attempts(executables)
    );
}

/// Relays each `mimux workspace watch` that notebook's `ssh` sends to the hub on to the watching
/// server at `watcher_port`, as the watching box's `mimux` would, telling the `ssh` under
/// `notebook_root` where the relay listens.
async fn relay_peer_watches(
    notebook: &LabBox,
    notebook_root: &Path,
    watcher_port: u16,
) -> tokio::task::JoinHandle<()> {
    let listener = tokio::net::TcpListener::bind((notebook.hub_address(), 0))
        .await
        .unwrap();
    let address = listener.local_addr().unwrap();
    std::fs::write(
        notebook_root.join("bin/peer-relay-address"),
        format!("{}/{}", address.ip(), address.port()),
    )
    .unwrap();
    tokio::spawn(async move {
        while let Ok((connection, _)) = listener.accept().await {
            tokio::spawn(relay_workspace_watch(connection, watcher_port));
        }
    })
}

/// Joins notebook, whose data lives under `notebook_root` and whose server `notebook` reaches,
/// to the watching server, and has it read its peers again.
async fn join_watcher(notebook_root: &Path, notebook: &support::Channel) {
    let database = mimux_infra::db::database_path_in(&root_data(notebook_root));
    let pool = mimux_infra::db::build_runtime_pool(&database)
        .await
        .unwrap();
    sqlx::query("INSERT INTO replica_peer (peer_machine, sync_rev, joined_at) VALUES (?1, 0, 0)")
        .bind(support::HOST_NAME)
        .execute(&pool)
        .await
        .unwrap();
    pool.close().await;
    pb::workspace_service_client::WorkspaceServiceClient::new(notebook.clone())
        .sync_workspace_peers(pb::SyncWorkspacePeersRequest {})
        .await
        .unwrap();
}

/// A box whose server follows a stand-in logind and GNOME idle monitor, answers its `mimux` over
/// `ssh`, and serves its records to a watcher's `mimux workspace watch`.
struct AnnouncingBox {
    root: tempfile::TempDir,
    logind: FakeLogind,
    _idle_monitor: FakeIdleMonitor,
    server: support::ServerProcess,
    _tailnet: support::network_lab::LoopbackForward,
    _watch_relay: support::network_lab::BoxService,
}

impl AnnouncingBox {
    /// Starts the box with `peers` as its configured hosts, each reached through the relay that
    /// `peer-relay-address` beside its `ssh` names.
    async fn start(lab_box: &LabBox, peers: &[&str]) -> Self {
        write_executable(&lab_box.login_directory().join("mimux"), BOX_MIMUX);
        crate::remote_hosts::write_relay_frames(lab_box.login_directory());
        std::fs::write(
            lab_box.login_directory().join("watch-relay.bash"),
            WATCH_RELAY,
        )
        .unwrap();
        let root = tempfile::tempdir().unwrap();
        let logind = FakeLogind::start(&root.path().join("system-bus")).await;
        let idle_monitor =
            FakeIdleMonitor::start(&root.path().join("session-bus"), Duration::from_hours(1)).await;
        let server =
            start_announcing_box_server(lab_box, root.path(), peers, &logind, &idle_monitor);
        Self {
            _tailnet: lab_box.forward_to_loopback(server.port()),
            _watch_relay: serve_workspace_watches(lab_box, server.port()),
            root,
            logind,
            _idle_monitor: idle_monitor,
            server,
        }
    }
}

/// Has notebook's logind say it is about to sleep while a client streams from notebook, and checks
/// that the client hears why before its connection closes, that the watching server lists notebook
/// asleep for that reason at once, and that logind waits for notebook no longer than its bound;
/// returns how soon notebook was listed asleep and how long logind waited.
async fn go_to_sleep(
    notebook_https: SocketAddr,
    logind: &FakeLogind,
    machine_held: support::fake_logind::Inhibitor,
    hosts: &mut support::streaming::ClientStream,
) -> (Duration, Duration) {
    let client = StreamConnection::connect(
        support::stream_bootstrap_at(notebook_https).await,
        &support::stream_origin(notebook_https),
    )
    .await
    .unwrap();

    let released = tokio::spawn(machine_held.released());
    let announced = Instant::now();
    let announced_at = jiff::Timestamp::now().as_millisecond();
    logind.prepare_for_sleep(true).await;
    let mimux_wire::host_power::StreamConnectionNotice::GoingDown { down, .. } =
        client.notice().await;
    assert_eq!(
        down,
        mimux_models::RemoteHostPowerDown::Sleep(mimux_models::RemoteHostSleepReason::Idle),
        "notebook's own client hears it goes to sleep, and why"
    );
    assert!(
        timeout(Duration::from_secs(2), client.closed())
            .await
            .is_ok(),
        "notebook kept its client's connection open as it went to sleep"
    );
    let asleep = notebook_where(hosts, |host| {
        host.unavailability.as_ref().is_some_and(|unavailability| {
            unavailability.cause() == pb::RemoteHostUnavailableCause::WentToSleep
                && unavailability.sleep_reason() == pb::RemoteHostSleepReason::Idle
        })
    })
    .await;
    let listed_after = announced.elapsed();
    let held_for = released.await.unwrap();
    assert_asleep_since(&asleep, announced_at);
    assert!(
        listed_after < ANNOUNCED_LISTING_MAX,
        "notebook was listed asleep {listed_after:?} after it announced it"
    );
    assert!(
        held_for < Duration::from_millis(1_500),
        "logind waited {held_for:?} for notebook's announcement"
    );
    (listed_after, held_for)
}

/// Checks that the watching server lists notebook as asleep since about `announced_at`, with an
/// open sleep record from then.
fn assert_asleep_since(asleep: &pb::RemoteHostSessions, announced_at: i64) {
    let connection = asleep.connection.unwrap();
    let since = connection.unavailable_since_unix_millis.unwrap();
    assert!(
        (since - announced_at).abs() < 1_000,
        "notebook is listed asleep since {since}, a second or more from its announcement at \
         {announced_at}"
    );
    assert_eq!(
        connection
            .last_sleep
            .map(|sleep| (sleep.slept_at_unix_millis, sleep.woke_at_unix_millis)),
        Some((since, None))
    );
}

/// Lists the watching server's sessions every so often for `duration`, as open session lists do,
/// each asking it to list the hosts again.
async fn keep_listing_sessions(channel: &support::Channel, duration: Duration) {
    let mut sessions = TerminalSessionServiceClient::new(channel.clone());
    let until = Instant::now() + duration;
    while Instant::now() < until {
        sessions
            .list_terminal_sessions(pb::ListTerminalSessionsRequest {})
            .await
            .unwrap();
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// The messages the watching server under `root` logged about notebook that start with `prefix`.
fn notebook_messages(root: &Path, prefix: &str) -> Vec<String> {
    let log = root.join("xdg-state/mimux/logs/mimux-server.jsonl");
    std::fs::read_to_string(log)
        .unwrap_or_default()
        .lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .filter(|event| event["fields"]["host"] == "notebook")
        .filter_map(|event| event["fields"]["message"].as_str().map(str::to_owned))
        .filter(|message| message.starts_with(prefix))
        .collect()
}

/// Starts a hermetic server on `lab_box` named after it, listening on the box's loopback, with
/// `logind` as its system's logind, `idle_monitor` as GNOME's, a `gsettings` that says GNOME
/// suspends after an hour without input, and `peers` as its configured hosts, reached through
/// [`PEER_SSH`].
fn start_announcing_box_server(
    lab_box: &LabBox,
    root: &Path,
    peers: &[&str],
    logind: &FakeLogind,
    idle_monitor: &FakeIdleMonitor,
) -> support::ServerProcess {
    let executables = root.join("bin");
    std::fs::create_dir_all(&executables).unwrap();
    write_executable(
        &executables.join("gsettings"),
        &support::fake_logind::gsettings_idle_suspend(3_600),
    );
    if !peers.is_empty() {
        write_executable(&executables.join("ssh"), PEER_SSH);
    }
    let configuration = root.join("config.toml");
    std::fs::write(
        &configuration,
        format!("[remote]\nname = \"notebook\"\nhosts = {peers:?}\n"),
    )
    .unwrap();
    support::migrate_data_home(&root.join(".run/dev-state/data"));
    let (system_bus, session_bus) = (
        logind.address().to_owned(),
        idle_monitor.address().to_owned(),
    );
    let installation = lab_box.tailscale_installation();
    lab_box
        .run(|| {
            support::spawn_on_free_port(|port| {
                installation
                    .server_command(root, &[&executables])
                    .args(["--hermetic", "--port", &port.to_string()])
                    .args(support::WEBTRANSPORT_PORT_EPHEMERAL_ARGS)
                    .args(support::network_lab::BOX_SERVER_WEBTRANSPORT_ARGS)
                    .env("MIMUX_CONFIG", &configuration)
                    .env("DBUS_SYSTEM_BUS_ADDRESS", &system_bus)
                    .env("DBUS_SESSION_BUS_ADDRESS", &session_bus)
                    .stdout(Stdio::piped())
                    .spawn()
                    .unwrap()
            })
        })
        .running_from(installation)
}

/// Relays each `mimux workspace watch` that reaches notebook to its server's record stream, as
/// notebook's own `mimux` does, writing each response as a length-prefixed frame.
fn serve_workspace_watches(lab_box: &LabBox, server_port: u16) -> support::network_lab::BoxService {
    let (bound, port) = std::sync::mpsc::sync_channel(1);
    let service = lab_box.serve(move || async move {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        bound.send(listener.local_addr().unwrap().port()).unwrap();
        while let Ok((connection, _)) = listener.accept().await {
            tokio::spawn(relay_workspace_watch(connection, server_port));
        }
    });
    let port = port.recv_timeout(Duration::from_secs(5)).unwrap();
    std::fs::write(
        lab_box.login_directory().join("watch-relay-port"),
        port.to_string(),
    )
    .unwrap();
    service
}

async fn relay_workspace_watch(connection: tokio::net::TcpStream, server_port: u16) {
    use futures_util::SinkExt as _;
    use mimux_wire::workspace::watch_environment;
    use tokio::io::{AsyncBufReadExt as _, AsyncWriteExt as _};

    let (input, mut output) = connection.into_split();
    let mut input = tokio::io::BufReader::new(input);
    let mut variables = String::new();
    if input.read_line(&mut variables).await.is_err() {
        return;
    }
    let (cursor, acknowledges) = variables.trim().split_once(' ').unwrap_or((&variables, ""));
    let request = watch_environment::watch_request(|name| match name {
        watch_environment::WORKSPACE_WATCH_CURSOR_VARIABLE => Some(cursor.trim().to_owned()),
        watch_environment::WORKSPACE_WATCH_ACKNOWLEDGES_AS_VARIABLE => {
            Some(acknowledges.to_owned())
        }
        _ => None,
    });
    let connection = support::stream_connection(server_port).await;
    let mut stream = connection
        .open(pb::stream_open::Request::Workspace(request))
        .await
        .unwrap();
    let mut acknowledgements = support::received_frames(input);
    loop {
        tokio::select! {
            acknowledgement = acknowledgements.recv() => {
                let Some(acknowledgement) = acknowledgement else { return };
                if stream.send(acknowledgement.into()).await.is_err() {
                    return;
                }
            }
            response = stream.message::<pb::WatchWorkspaceResponse>() => {
                let Ok(Some(response)) = response else { return };
                let frame = response.encode_to_vec();
                let length = u32::try_from(frame.len()).unwrap().to_be_bytes();
                if output.write_all(&length).await.is_err() || output.write_all(&frame).await.is_err() {
                    return;
                }
            }
        }
    }
}

/// Joins the watching server, whose data lives under `root`, to notebook, whose server's data
/// lives under `notebook_root`, as a first merge leaves them: one workspace in both databases.
async fn join_notebook(root: &Path, notebook_root: &Path) {
    let notebook_data = root_data(notebook_root);
    let notebook_database = mimux_infra::db::database_path_in(&notebook_data);
    let pool = mimux_infra::db::build_runtime_pool(&notebook_database)
        .await
        .unwrap();
    sqlx::query("PRAGMA wal_checkpoint(TRUNCATE)")
        .execute(&pool)
        .await
        .unwrap();
    pool.close().await;
    let data = root.join("xdg-data");
    support::migrate_data_home(&data);
    let database = mimux_infra::db::database_path_in(&data);
    for suffix in ["-wal", "-shm"] {
        let _ = std::fs::remove_file(format!("{}{suffix}", database.display()));
    }
    std::fs::copy(&notebook_database, &database).unwrap();
    let pool = mimux_infra::db::build_runtime_pool(&database)
        .await
        .unwrap();
    sqlx::query("INSERT INTO replica_peer (peer_machine, sync_rev, joined_at) VALUES (?1, 0, 0)")
        .bind("notebook")
        .execute(&pool)
        .await
        .unwrap();
    pool.close().await;
}

fn root_data(root: &Path) -> std::path::PathBuf {
    root.join(".run/dev-state/data")
}

/// Waits until the server `channel` reaches pulls `peer`'s records over its stream.
async fn wait_until_replicating(channel: &support::Channel, peer: &str) {
    let mut workspace = pb::workspace_service_client::WorkspaceServiceClient::new(channel.clone());
    let mut last = None;
    let synced = timeout(LISTING_WAIT_MAX, async {
        loop {
            let peer = workspace
                .get_workspace_replication(pb::GetWorkspaceReplicationRequest {})
                .await
                .unwrap()
                .into_inner()
                .peers
                .into_iter()
                .find(|replicated| replicated.machine == peer);
            if peer.as_ref().is_some_and(|peer| {
                matches!(
                    peer.state,
                    Some(pb::workspace_peer_replication::State::Synced(_))
                )
            }) {
                return;
            }
            last = peer;
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await;
    assert!(synced.is_ok(), "the server replicates {peer} as {last:?}");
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
        self.write(online, last_seen, "0001-01-01T00:00:00Z", &current_address);
    }

    /// Reports notebook's machine online, without a direct path to it, as Tailscale keeps doing
    /// for hours after a machine went silent.
    fn report_online_through_the_relay(&self, last_seen: &str, last_handshake: &str) {
        self.write(true, last_seen, last_handshake, "");
    }

    fn write(&self, online: bool, last_seen: &str, last_handshake: &str, current_address: &str) {
        let status = format!(
            r#"{{"BackendState": "Running", "Self": {{"HostName": "watcher", "Online": true}},
  "Health": [],
  "Peer": {{"nodekey:notebook": {{"HostName": "notebook",
    "DNSName": "notebook.example-tailnet.ts.net.", "TailscaleIPs": ["100.64.0.9"],
    "Online": {online}, "LastSeen": "{last_seen}", "LastHandshake": "{last_handshake}",
    "CurAddr": "{current_address}"}}}}}}"#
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
    let mut terminal = open_attachment(watcher_port).await;
    let frame = timeout(LISTING_WAIT_MAX, terminal.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    decode_terminal_server_frame(frame).unwrap()
}

/// Opens a stream that attaches notebook's `alpha` through the watching server.
async fn open_attachment(watcher_port: u16) -> support::streaming::TerminalClientStream {
    support::streaming::TerminalClientStream::new(
        support::open_stream(
            watcher_port,
            pb::stream_open::Request::Terminal(encode_terminal_hello(&TerminalHello {
                phone: false,
                resize_notifications: false,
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
    )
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
    let installation = lab_box.tailscale_installation();
    lab_box
        .run(|| {
            support::spawn_on_free_port(|port| {
                installation
                    .server_command(root, &[])
                    .args(["--hermetic", "--port", &port.to_string()])
                    .args(support::WEBTRANSPORT_PORT_EPHEMERAL_ARGS)
                    .args(support::network_lab::BOX_SERVER_WEBTRANSPORT_ARGS)
                    .stdout(Stdio::piped())
                    .spawn()
                    .unwrap()
            })
        })
        .running_from(installation)
}

/// Answers `tailscale status --json` with `tailscale-status.json` beside it, and as a box whose
/// tailscaled does not run without it. It answers `tailscale ping`, which it records in
/// `tailscale-pings`, as tailscaled would for the box whose address `tailscale-ping-box` beside it
/// holds: with a reply when a connection to the box's `sshd` opens within the ping's 3 s, with
/// none otherwise, and as a box whose tailscaled does not run without that file.
const WATCHER_TAILSCALE: &str = r#"#!/bin/sh
status="$(dirname "$0")/tailscale-status.json"
if [ "$1" = ping ]; then
  printf '%s\n' "$*" >> "$(dirname "$0")/tailscale-pings"
  for argument in "$@"; do address="$argument"; done
  box="$(cat "$(dirname "$0")/tailscale-ping-box" 2>/dev/null)" || {
    echo 'failed to connect to local tailscaled' >&2; exit 1
  }
  if timeout 3 bash -c "exec 3<>/dev/tcp/$box/22" 2>/dev/null; then
    echo "pong from notebook ($address) via DERP(lab) in 1ms"; exit 0
  fi
  echo "ping \"$address\" timed out"; echo 'no reply' >&2; exit 1
fi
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
    start_watcher_with_ssh_options(lab, root, timers, &[])
}

/// Starts the server [`start_watcher`] starts, with `ssh_options` ahead of the options it gives
/// each `ssh` connection, where `ssh` takes the first value of each.
fn start_watcher_with_ssh_options(
    lab: &NetworkLab,
    root: &Path,
    timers: support::RemoteHostTimerDivisor,
    ssh_options: &[&str],
) -> support::ServerProcess {
    let executables = root.join("bin");
    std::fs::create_dir_all(&executables).unwrap();
    // A watcher started again in the same root finds the link made the first time.
    if !executables.join("tmux").exists() {
        std::os::unix::fs::symlink("/usr/bin/true", executables.join("tmux")).unwrap();
    }
    write_executable(&executables.join("tailscale"), WATCHER_TAILSCALE);
    write_executable(
        &executables.join("ssh"),
        &format!(
            "#!/bin/sh\n[ \"$1\" = -G ] || printf '%s\\n' \"$*\" >> \"$(dirname \"$0\")/ssh-attempts\"\nexec '{}' {} \"$@\"\n",
            lab.ssh_directory().join("ssh").display(),
            ssh_options.join(" ")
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
    wait_for_listing_within(channel, LISTING_WAIT_MAX, accepts).await
}

/// Waits up to `wait_max` for the watching server to hold `notebook` as `accepts` does,
/// returning the host.
async fn wait_for_listing_within(
    channel: &support::Channel,
    wait_max: Duration,
    accepts: impl Fn(&pb::RemoteHostSessions) -> bool,
) -> pb::RemoteHostSessions {
    let mut sessions = TerminalSessionServiceClient::new(channel.clone());
    let mut last = None;
    let found = timeout(wait_max, async {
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

fn write_executable(path: &Path, content: &str) {
    std::fs::write(path, content).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}
