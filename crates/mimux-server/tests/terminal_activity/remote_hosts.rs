//! Activity of tabs on the configured host `notebook`, reached through a stub `ssh`, beside this
//! machine's stub tmux sessions.

use std::{
    path::{Path, PathBuf},
    process::Child,
    time::{Duration, Instant},
};

use futures_util::SinkExt as _;
use mimux_models::terminal_activity::{
    TerminalActivitySnapshot, TerminalAttentionVersion, TerminalTitle,
};
use mimux_wire::{
    pb,
    terminal_activity::{self, TerminalActivityClientFrame},
};
use prost::Message as _;

use super::{
    ActivitySocket, activity_of, advanced_within, append_line, connect, emit_output, fixture,
    observed, snapshot, subscribe, support, titled, wait_for_scans,
};

/// Answers as `notebook` does: its listing and pane scans read `remote-panes`, and an observer
/// of a session follows `remote-output-<session>`. `remote-scan-hangs` stalls scans, and
/// `remote-observer-fails` fails observers as a host that stopped answering does.
const REMOTE_SSH: &str = r#"
root=$(dirname "$0")
for argument in "$@"; do remote="$argument"; done
case "$remote" in
  *"'list-sessions'"*) cut -f 2 "$root/remote-panes" | sort -u ;;
  *"'list-panes'"*)
    printf 'scan\n' >> "$root/remote-scans"
    [ -f "$root/remote-scan-hangs" ] && exec sleep 30
    cat "$root/remote-panes" ;;
  *"'-C' 'attach-session'"*)
    name=$(printf '%s\n' "$remote" | sed "s/.*'=\(.*\)'$/\1/")
    printf '%s\n' "$name" >> "$root/remote-observers"
    if [ -f "$root/remote-observer-fails" ]; then
      printf 'ssh: connect to host notebook port 22: No route to host\n' >&2
      exit 255
    fi
    printf '%s\n' "$$" > "$root/remote-observer-pid-$name"
    touch "$root/remote-output-$name"
    read -r command
    printf 'mimux-output-observer-ready\n%%end 1 1 0\n'
    exec tail -n 0 -f "$root/remote-output-$name" ;;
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

fn emit_remote_output(directory: &Path, name: &str, line: &str) {
    append_line(&directory.join(format!("remote-output-{name}")), line);
}

fn line_count(path: PathBuf) -> usize {
    std::fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .count()
}

fn spawn_server(port: u16, root: &Path, executable_directory: &Path) -> Child {
    support::migrate_data_home(&root.join("xdg-data"));
    let config = root.join("config.toml");
    std::fs::write(&config, "[remote]\nhosts = [\"notebook\"]\n").unwrap();
    support::server_command(root, &[executable_directory])
        .args([
            "--port",
            &port.to_string(),
            "--interface",
            "127.0.0.1",
            "--mux",
            "tmux",
        ])
        .env("MIMUX_CONFIG", config)
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap()
}

async fn wait_for_lines(path: PathBuf, count: usize, what: &str) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(8);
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
    let server =
        support::spawn_on_free_port(|port| spawn_server(port, root.path(), fixture.path()));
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

    emit_remote_output(fixture.path(), "work", "%output %5 ring\\007");
    let rang = advanced_within(&mut socket, "notebook:work", remote, Duration::from_secs(4)).await;
    let current = until_snapshot(&mut socket, Duration::from_secs(2), |_| true).await;
    assert_eq!(attention(&current, "work"), Some(local));

    let scans = fixture.path().join("remote-scans");
    let scanned = line_count(scans.clone());
    wait_for_lines(scans, scanned + 1, "remote scans").await;
    write_remote_panes(fixture.path(), "%5\twork\t1\tclaude\t\u{2736} Fix bug\n");
    emit_remote_output(
        fixture.path(),
        "work",
        "%output %5 \\033]2;\u{2736} Fix bug\\007",
    );
    let title = TerminalTitle::from_text("\u{2736} Fix bug");
    // Well within the five seconds until the host's next periodic scan.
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

#[tokio::test]
async fn subscriptions_from_clients_without_remote_fields_follow_only_this_machine() {
    let root = tempfile::tempdir().unwrap();
    let fixture = remote_fixture();
    let server =
        support::spawn_on_free_port(|port| spawn_server(port, root.path(), fixture.path()));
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
    for file in ["remote-scans", "remote-observers"] {
        assert_eq!(line_count(fixture.path().join(file)), 0, "{file}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failing_host_backs_off_without_delaying_this_machines_activity() {
    let root = tempfile::tempdir().unwrap();
    let fixture = remote_fixture();
    std::fs::write(fixture.path().join("remote-observer-fails"), "").unwrap();
    let server =
        support::spawn_on_free_port(|port| spawn_server(port, root.path(), fixture.path()));
    let mut socket = connect(server.port()).await;
    subscribe(&mut socket, &["work", "notebook:work"]).await;
    let local = observed(&mut socket, "work").await.unwrap();
    let observers = fixture.path().join("remote-observers");
    wait_for_lines(observers.clone(), 1, "remote observer attempts").await;
    let first_attempt = Instant::now();

    std::fs::write(fixture.path().join("remote-scan-hangs"), "").unwrap();
    let scans = fixture.path().join("remote-scans");
    let scanned = line_count(scans.clone());
    wait_for_lines(scans, scanned + 1, "remote scans").await;
    emit_output(fixture.path(), "work", "%output %1 ring\\007");
    advanced_within(&mut socket, "work", local, Duration::from_secs(2)).await;

    // Retries wait two, then four, then eight seconds; without backing off, a failing observer
    // would retry every two seconds.
    tokio::time::sleep(Duration::from_secs(10).saturating_sub(first_attempt.elapsed())).await;
    let attempts = line_count(observers);
    assert!((2..=3).contains(&attempts), "{attempts} observer attempts");
}

#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread")]
async fn closing_a_remote_tab_stops_its_observer_and_its_hosts_scans() {
    let root = tempfile::tempdir().unwrap();
    let fixture = remote_fixture();
    let server =
        support::spawn_on_free_port(|port| spawn_server(port, root.path(), fixture.path()));
    let mut socket = connect(server.port()).await;
    subscribe(&mut socket, &["work", "notebook:work"]).await;
    assert!(observed(&mut socket, "notebook:work").await.is_some());
    let pid = std::fs::read_to_string(fixture.path().join("remote-observer-pid-work")).unwrap();
    let pid = pid.trim();
    assert!(!reaped(pid));

    subscribe(&mut socket, &["work"]).await;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
    while !reaped(pid) {
        assert!(
            tokio::time::Instant::now() < deadline,
            "the remote observer outlived its tab"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    until_snapshot(&mut socket, Duration::from_secs(2), |snapshot| {
        activity_of(snapshot, "notebook:work").is_none()
    })
    .await;
    let scans = fixture.path().join("remote-scans");
    let scanned = line_count(scans.clone());
    // Longer than the five seconds between a host's scans.
    tokio::time::sleep(Duration::from_millis(5500)).await;
    assert_eq!(line_count(scans), scanned);
}
