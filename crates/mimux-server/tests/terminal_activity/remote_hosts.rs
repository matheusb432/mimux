//! Activity of tabs on the configured host `notebook`, reached through a stub `ssh`, beside this
//! machine's stub tmux sessions.

use std::{
    path::{Path, PathBuf},
    process::Child,
    time::{Duration, Instant},
};

use mimux_models::terminal_activity::{
    TerminalActivitySnapshot, TerminalAttentionVersion, TerminalTitle,
};
use mimux_wire::{
    pb,
    terminal_activity::{self, TerminalActivityClientFrame},
};
use prost::Message as _;

use super::{
    ActivitySocket, activity_of, advanced_within, connect, emit_output, fixture, observed,
    snapshot, subscribe, support, titled, wait_for_scans,
};

/// Answers as `notebook`'s Mimux does: its pane scans, which also list its sessions, print
/// `remote-panes`, whose tab-separated lines name each pane, its session, whether it shows, its
/// program, and its title; a separate session listing is counted in `remote-listings`.
/// `remote-scan-hangs` stalls scans. It streams activity only while `remote-watch-frames`
/// exists, replaying that file's frames and recording its input in `remote-watch-input`;
/// otherwise its server is not running.
const REMOTE_SSH: &str = r#"
root=$(dirname "$0")
for argument in "$@"; do remote="$argument"; done
case "$remote" in
  *"'mimux' 'terminal' 'list' '--json'"*)
    printf 'listing\n' >> "$root/remote-listings"
    cut -f 2 "$root/remote-panes" | sort -u \
      | awk 'BEGIN { printf "[" } { printf "%s\"%s\"", (NR > 1 ? "," : ""), $0 } END { printf "]" }' ;;
  *"'mimux' 'terminal' 'panes' '--json'"*)
    printf 'scan\n' >> "$root/remote-scans"
    [ -f "$root/remote-scan-hangs" ] && exec sleep 30
    awk -F '\t' 'BEGIN { printf "[" }
      { printf "%s{\"session_name\":\"%s\",\"panes\":[{\"pane_id\":\"%s\",\"active\":%s,\"foreground_command\":\"%s\",\"title\":\"%s\"}]}",
          (NR > 1 ? "," : ""), $2, $1, ($3 == "1" ? "true" : "false"), $4, $5 }
      END { printf "]" }' "$root/remote-panes" ;;
  *"'mimux' 'terminal' 'activity' 'watch'"*)
    printf 'watch\n' >> "$root/remote-watches"
    if [ ! -f "$root/remote-watch-frames" ]; then
      printf 'mimux: the server is not running\n' >&2
      exit 5
    fi
    printf '%s\n' "$$" > "$root/remote-watch-pid"
    # A background command reads /dev/null unless given another descriptor of the input.
    exec 3<&0
    cat <&3 >> "$root/remote-watch-input" &
    exec tail -c +1 -f "$root/remote-watch-frames" ;;
  *) printf 'unexpected ssh command: %s\n' "$remote" >&2; exit 64 ;;
esac
"#;

/// This machine's stub tmux beside `notebook`, which runs `work`, the namesake of this machine's
/// session, showing `vim` titled `notes.md`.
fn remote_fixture() -> tempfile::TempDir {
    let directory = fixture();
    let runner = Path::new(env!("CARGO_MANIFEST_DIR")).join("../mimux-infra/tests/fixtures/tmux");
    std::os::unix::fs::symlink(runner, directory.path().join("ssh")).unwrap();
    std::fs::write(directory.path().join("ssh.fixture"), REMOTE_SSH).unwrap();
    write_remote_panes(
        directory.path(),
        "%5\twork\t1\tvim\tnotes.md\n%6\tlab\t1\tzsh\t\n",
    );
    directory
}

fn write_remote_panes(directory: &Path, panes: &str) {
    std::fs::write(directory.join("remote-panes.next"), panes).unwrap();
    std::fs::rename(
        directory.join("remote-panes.next"),
        directory.join("remote-panes"),
    )
    .unwrap();
}

fn line_count(path: PathBuf) -> usize {
    std::fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .count()
}

fn spawn_server(
    port: u16,
    root: &Path,
    executable_directory: &Path,
    timers: support::RemoteHostTimerDivisor,
) -> Child {
    support::migrate_data_home(&root.join("xdg-data"));
    let config = root.join("config.toml");
    std::fs::write(
        &config,
        "[remote]\nname = \"test-host\"\nhosts = [\"notebook\"]\n",
    )
    .unwrap();
    support::server_command(root, &[executable_directory])
        .args([
            "--port",
            &port.to_string(),
            "--interface",
            "127.0.0.1",
            "--mux",
            "tmux",
        ])
        .args(timers.server_args())
        .env("MIMUX_CONFIG", config)
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap()
}

async fn wait_for_lines(path: PathBuf, count: usize, what: &str) {
    wait_for_lines_within(path, count, what, Duration::from_secs(8)).await;
}

async fn wait_for_lines_within(path: PathBuf, count: usize, what: &str, limit: Duration) {
    let deadline = tokio::time::Instant::now() + limit;
    while line_count(path.clone()) < count {
        assert!(
            tokio::time::Instant::now() < deadline,
            "{what} never reached {count}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// Whether the process ended and its parent reaped it.
#[cfg(target_os = "linux")]
fn reaped(pid: &str) -> bool {
    !Path::new("/proc").join(pid).exists()
}

/// Reads snapshots until one satisfies `reached`. Each read first requests the current snapshot,
/// so a frame always arrives even when nothing changes.
async fn until_snapshot(
    socket: &mut ActivitySocket,
    limit: Duration,
    reached: impl Fn(&TerminalActivitySnapshot) -> bool,
) -> TerminalActivitySnapshot {
    tokio::time::timeout(limit, async {
        loop {
            socket
                .send(bytes::Bytes::from(terminal_activity::encode_client(
                    TerminalActivityClientFrame::Refresh,
                )))
                .await
                .unwrap();
            let snapshot = snapshot(socket).await;
            if reached(&snapshot) {
                return snapshot;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .unwrap()
}

fn attention(snapshot: &TerminalActivitySnapshot, key: &str) -> Option<TerminalAttentionVersion> {
    activity_of(snapshot, key).and_then(|activity| activity.attention)
}

#[tokio::test]
async fn a_remote_tabs_title_and_attention_reach_the_stream_apart_from_its_namesake() {
    let root = tempfile::tempdir().unwrap();
    let fixture = remote_fixture();
    std::fs::write(fixture.path().join("remote-watch-frames"), b"").unwrap();
    relay_remote_activity(fixture.path(), &[("work", 3, "notes.md")]);
    let server = support::spawn_on_free_port(|port| {
        spawn_server(
            port,
            root.path(),
            fixture.path(),
            support::RemoteHostTimerDivisor::WHOLE,
        )
    });
    let mut socket = connect(server.port()).await;
    subscribe(&mut socket, &["work", "notebook:work"]).await;
    let titled_snapshot = until_snapshot(&mut socket, Duration::from_secs(6), |snapshot| {
        attention(snapshot, "work").is_some()
            && attention(snapshot, "notebook:work").is_some()
            && titled(snapshot, "notebook:work") == TerminalTitle::from_text("notes.md")
    })
    .await;
    let (local, remote) = (
        attention(&titled_snapshot, "work").unwrap(),
        attention(&titled_snapshot, "notebook:work").unwrap(),
    );
    assert_eq!(remote.revision(), 0);
    assert_ne!(local.generation(), remote.generation());
    assert_eq!(
        titled(&titled_snapshot, "work"),
        TerminalTitle::from_text("cargo")
    );
    assert!(
        activity_of(&titled_snapshot, "notebook:lab").is_none(),
        "unsubscribed remote sessions stay out of snapshots"
    );

    relay_remote_activity(fixture.path(), &[("work", 4, "notes.md")]);
    let rang = advanced_within(&mut socket, "notebook:work", remote, Duration::from_secs(4)).await;
    let current = until_snapshot(&mut socket, Duration::from_secs(2), |_| true).await;
    assert_eq!(attention(&current, "work"), Some(local));

    relay_remote_activity(fixture.path(), &[("work", 4, "\u{2736} Fix bug")]);
    let title = TerminalTitle::from_text("\u{2736} Fix bug");
    let retitled = until_snapshot(&mut socket, Duration::from_secs(3), |snapshot| {
        titled(snapshot, "notebook:work") == title
    })
    .await;
    assert_eq!(
        attention(&retitled, "notebook:work"),
        Some(rang),
        "titles leave attention alone"
    );
}

/// Appends a frame of the host's activity stream as its `mimux terminal activity watch` relays
/// it.
fn relay_remote_activity(directory: &Path, sessions: &[(&str, u64, &str)]) {
    use std::io::Write as _;
    let activities = sessions.iter().map(|(name, revision, title)| {
        (
            super::activity_session(name),
            mimux_models::terminal_activity::TerminalSessionActivity {
                attention: Some(TerminalAttentionVersion::new(41, *revision)),
                title: TerminalTitle::from_text(title),
                tool: None,
            },
        )
    });
    let frame = terminal_activity::encode(&TerminalActivitySnapshot::Known(
        mimux_models::terminal_activity::TerminalSessionActivities::try_new(activities).unwrap(),
    ));
    let mut file = std::fs::OpenOptions::new()
        .append(true)
        .open(directory.join("remote-watch-frames"))
        .unwrap();
    file.write_all(&u32::try_from(frame.len()).unwrap().to_be_bytes())
        .unwrap();
    file.write_all(&frame).unwrap();
}

/// The subscriptions the host's Mimux read, in order.
fn remote_watch_subscriptions(directory: &Path) -> Vec<terminal_activity::DecodedClientFrame> {
    let input = std::fs::read(directory.join("remote-watch-input")).unwrap_or_default();
    let mut input = input.as_slice();
    let mut frames = Vec::new();
    while let Some((length, rest)) = input.split_first_chunk::<4>() {
        let length = u32::from_be_bytes(*length) as usize;
        if rest.len() < length {
            break;
        }
        let (frame, rest) = rest.split_at(length);
        frames.push(terminal_activity::decode_client_frame(frame).unwrap());
        input = rest;
    }
    frames
}

#[tokio::test]
async fn a_hosts_own_activity_stream_drives_its_sessions_until_its_mimux_stops() {
    let root = tempfile::tempdir().unwrap();
    let fixture = remote_fixture();
    std::fs::write(fixture.path().join("remote-watch-frames"), b"").unwrap();
    let server = support::spawn_on_free_port(|port| {
        spawn_server(
            port,
            root.path(),
            fixture.path(),
            support::RemoteHostTimerDivisor::WHOLE,
        )
    });
    let mut socket = connect(server.port()).await;
    super::subscribe_viewing(
        &mut socket,
        &["work", "notebook:work"],
        Some("notebook:work"),
    )
    .await;
    tokio::time::timeout(Duration::from_secs(6), async {
        while remote_watch_subscriptions(fixture.path()).is_empty() {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .unwrap();
    let subscription = remote_watch_subscriptions(fixture.path()).remove(0);
    assert!(subscription.subscribed_sessions_only);
    assert_eq!(
        subscription.frame,
        TerminalActivityClientFrame::Subscribe(
            mimux_models::terminal_activity::TerminalActivitySubscriptions::try_new(
                vec![super::activity_session("work")],
                Some(super::activity_session("work")),
            )
            .unwrap()
        ),
        "the host hears its own name for the session and that this machine shows it"
    );

    relay_remote_activity(fixture.path(), &[("work", 3, "peer: notes.md")]);
    let streamed = until_snapshot(&mut socket, Duration::from_secs(4), |snapshot| {
        attention(snapshot, "notebook:work").is_some()
            && titled(snapshot, "notebook:work") == TerminalTitle::from_text("peer: notes.md")
    })
    .await;
    let first = attention(&streamed, "notebook:work").unwrap();
    assert_eq!(
        first.revision(),
        0,
        "the host's first version is a baseline"
    );
    relay_remote_activity(fixture.path(), &[("work", 4, "peer: notes.md")]);
    advanced_within(&mut socket, "notebook:work", first, Duration::from_secs(4)).await;

    let scanned = super::scan_count(fixture.path());
    wait_for_scans(fixture.path(), scanned + 1).await;
    relay_remote_activity(fixture.path(), &[("work", 4, "peer: todo.md")]);
    // Well within the two-second interval that follows the scan just observed.
    until_snapshot(&mut socket, Duration::from_secs(1), |snapshot| {
        titled(snapshot, "notebook:work") == TerminalTitle::from_text("peer: todo.md")
    })
    .await;

    std::fs::remove_file(fixture.path().join("remote-watch-frames")).unwrap();
    let pid = std::fs::read_to_string(fixture.path().join("remote-watch-pid")).unwrap();
    std::process::Command::new("kill")
        .arg(pid.trim())
        .status()
        .unwrap();
    until_snapshot(&mut socket, Duration::from_secs(6), |snapshot| {
        attention(snapshot, "notebook:work").is_none()
    })
    .await;
    wait_for_lines(
        fixture.path().join("remote-watches"),
        2,
        "streams asked after the host's Mimux stopped",
    )
    .await;
}

#[tokio::test]
async fn one_scan_serves_a_hosts_listing_and_its_sessions_activity() {
    let root = tempfile::tempdir().unwrap();
    let fixture = remote_fixture();
    let server = support::spawn_on_free_port(|port| {
        spawn_server(
            port,
            root.path(),
            fixture.path(),
            support::RemoteHostTimerDivisor::WHOLE,
        )
    });
    let mut hosts = support::open_stream(
        server.port(),
        pb::stream_open::Request::RemoteHosts(pb::WatchRemoteHostsRequest {
            held_fingerprint: None,
        }),
    )
    .await;
    let mut socket = connect(server.port()).await;
    subscribe(&mut socket, &["notebook:work"]).await;
    until_snapshot(&mut socket, Duration::from_secs(6), |snapshot| {
        titled(snapshot, "notebook:work") == TerminalTitle::from_text("notes.md")
    })
    .await;
    let running = |response: &pb::WatchRemoteHostsResponse| {
        matches!(
            response.remote_hosts[0].listing,
            Some(pb::remote_host_sessions::Listing::Running(_))
        )
    };
    tokio::time::timeout(Duration::from_secs(2), async {
        while !running(&hosts.message().await.unwrap().unwrap()) {}
    })
    .await
    .unwrap();
    assert_eq!(line_count(fixture.path().join("remote-scans")), 1);
    assert_eq!(line_count(fixture.path().join("remote-listings")), 0);
}

#[tokio::test]
async fn subscriptions_from_clients_without_remote_fields_follow_only_this_machine() {
    let root = tempfile::tempdir().unwrap();
    let fixture = remote_fixture();
    let server = support::spawn_on_free_port(|port| {
        spawn_server(
            port,
            root.path(),
            fixture.path(),
            support::RemoteHostTimerDivisor::WHOLE,
        )
    });
    let mut socket = connect(server.port()).await;
    let legacy = pb::TerminalActivityClientFrame {
        payload: Some(pb::terminal_activity_client_frame::Payload::Subscriptions(
            pb::TerminalActivitySubscriptions {
                session_names: vec!["work".to_owned()],
                viewed_session_name: Some("work".to_owned()),
                ..Default::default()
            },
        )),
    };
    socket
        .send(bytes::Bytes::from(legacy.encode_to_vec()))
        .await
        .unwrap();
    assert!(observed(&mut socket, "work").await.is_some());
    wait_for_scans(fixture.path(), 2).await;
    let snapshot = until_snapshot(&mut socket, Duration::from_secs(2), |snapshot| {
        matches!(snapshot, TerminalActivitySnapshot::Known(_))
    })
    .await;
    assert!(
        matches!(&snapshot, TerminalActivitySnapshot::Known(sessions)
            if sessions.iter().all(|(session, _)| session.host().is_none())),
        "{snapshot:?}"
    );
    assert!(
        line_count(fixture.path().join("remote-scans")) <= 1,
        "only the listing as the server starts scans a host nobody follows"
    );
    assert_eq!(line_count(fixture.path().join("remote-watches")), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failing_host_backs_off_without_delaying_this_machines_activity() {
    // Four keeps each retry long beside the time a failing attempt takes on a loaded machine.
    let timers = support::RemoteHostTimerDivisor(4);
    let root = tempfile::tempdir().unwrap();
    let fixture = remote_fixture();
    let server =
        support::spawn_on_free_port(|port| spawn_server(port, root.path(), fixture.path(), timers));
    let mut socket = connect(server.port()).await;
    subscribe(&mut socket, &["work", "notebook:work"]).await;
    let local = observed(&mut socket, "work").await.unwrap();
    let watches = fixture.path().join("remote-watches");
    wait_for_lines(watches.clone(), 1, "remote stream attempts").await;
    let first_attempt = Instant::now();

    // Retries wait two, then four, then eight seconds, shortened; without backing off, a failing
    // stream would retry every two.
    let window = timers.divide(Duration::from_secs(10));
    tokio::time::sleep(window.saturating_sub(first_attempt.elapsed())).await;
    let attempts = line_count(watches);
    assert!((2..=3).contains(&attempts), "{attempts} stream attempts");

    std::fs::write(fixture.path().join("remote-scan-hangs"), "").unwrap();
    let scans = fixture.path().join("remote-scans");
    let scanned = line_count(scans.clone());
    // The host's next periodic scan, at most fifteen seconds, shortened, after its last.
    let scan_interval = timers.divide(Duration::from_secs(15));
    wait_for_lines_within(
        scans,
        scanned + 1,
        "remote scans",
        scan_interval + Duration::from_secs(2),
    )
    .await;
    emit_output(fixture.path(), "work", "%output %1 ring\\007");
    advanced_within(&mut socket, "work", local, Duration::from_secs(2)).await;
}

#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread")]
async fn closing_a_remote_tab_stops_its_hosts_stream_and_scans() {
    let timers = support::RemoteHostTimerDivisor(10);
    let root = tempfile::tempdir().unwrap();
    let fixture = remote_fixture();
    std::fs::write(fixture.path().join("remote-watch-frames"), b"").unwrap();
    relay_remote_activity(fixture.path(), &[("work", 1, "notes.md")]);
    let server =
        support::spawn_on_free_port(|port| spawn_server(port, root.path(), fixture.path(), timers));
    let mut socket = connect(server.port()).await;
    subscribe(&mut socket, &["work", "notebook:work"]).await;
    assert!(observed(&mut socket, "notebook:work").await.is_some());
    let pid = std::fs::read_to_string(fixture.path().join("remote-watch-pid")).unwrap();
    let pid = pid.trim();
    assert!(!reaped(pid));

    subscribe(&mut socket, &["work"]).await;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
    while !reaped(pid) {
        assert!(
            tokio::time::Instant::now() < deadline,
            "the host's stream outlived its tab"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    until_snapshot(&mut socket, Duration::from_secs(2), |snapshot| {
        activity_of(snapshot, "notebook:work").is_none()
    })
    .await;
    let scans = fixture.path().join("remote-scans");
    let scanned = line_count(scans.clone());
    // Longer than the fifteen seconds, shortened, between a host's scans.
    tokio::time::sleep(timers.divide(Duration::from_secs(15)) + Duration::from_millis(500)).await;
    assert_eq!(line_count(scans), scanned);
}
