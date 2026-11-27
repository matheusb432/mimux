#![cfg(target_os = "linux")]
#![allow(clippy::unwrap_used, reason = "unwrap can be used in test setup")]

//! Puts a configured host to sleep in the [network lab](crate::support::network_lab) and checks
//! that every path to it goes silent, then answers again once it resumes.

use std::{net::SocketAddr, os::unix::fs::PermissionsExt as _, path::Path, process::Stdio};

use mimux_wire::pb::{
    self, remote_host_sessions::Listing,
    system_settings_service_client::SystemSettingsServiceClient,
    terminal_session_service_client::TerminalSessionServiceClient,
};
use tokio::time::{Duration, timeout};

use crate::support::{
    self,
    network_lab::{LabBox, NetworkLab},
    streaming::StreamConnection,
};

/// Answers as the sleeping box's Mimux does over `ssh`: it lists one session, and its activity
/// stream fails as a stopped server's does.
const BOX_MIMUX: &str = r#"#!/bin/sh
case "$*" in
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
    let watcher = start_watcher(&lab, watcher_root.path());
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

/// Starts a server in the lab's hub with `notebook` as its configured host, reached through the
/// lab's `ssh`.
fn start_watcher(lab: &NetworkLab, root: &Path) -> support::ServerProcess {
    let executables = root.join("bin");
    std::fs::create_dir(&executables).unwrap();
    std::os::unix::fs::symlink("/usr/bin/true", executables.join("tmux")).unwrap();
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
    let ssh = lab.ssh_directory();
    support::spawn_on_free_port(|port| {
        support::server_command(root, &[&ssh, &executables])
            .args([
                "--port",
                &port.to_string(),
                "--interface",
                "127.0.0.1",
                "--mux",
                "tmux",
            ])
            .args(support::WEBTRANSPORT_PORT_EPHEMERAL_ARGS)
            .args(support::RemoteHostTimerDivisor(10).server_args())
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
            if let Some(host) = last
                .as_ref()
                .filter(|host| host.listing.as_ref().is_some_and(&accepts))
            {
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
