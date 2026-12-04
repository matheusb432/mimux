//! Input typed into a terminal holds GNOME's idle suspend off through its session manager for a
//! short while after the last input, and the server tells its clients the box stays awake until
//! GNOME's idle-suspend delay has also passed since the hold ended, which GNOME counts it from. At
//! the login screen the hold is a weak logind sleep block that lasts a few minutes, for a service
//! that checks about once a minute.

use std::{os::unix::fs::PermissionsExt as _, path::Path, process::Stdio, time::Duration};

use mimux_wire::pb::{
    self, GetConnectionAuthenticationRequest, connection_service_client::ConnectionServiceClient,
};

use super::{connect_named_terminal, send_terminal_input, support};
use crate::support::fake_logind::{FakeGnomeSession, FakeLogind, gsettings_idle_suspend};

/// GNOME's idle-suspend delay as the stand-in `gsettings` reports it.
const IDLE_SUSPEND_SECONDS: u64 = 2;
/// Bounds a wait for the server to report a hold it took or ended.
const REPORT_WAIT_MAX: Duration = Duration::from_secs(10);

fn start_server(
    root: &Path,
    logind: &FakeLogind,
    gnome: &FakeGnomeSession,
) -> support::ServerProcess {
    let executables = root.join("bin");
    std::fs::create_dir_all(&executables).unwrap();
    let gsettings = executables.join("gsettings");
    std::fs::write(&gsettings, gsettings_idle_suspend(IDLE_SUSPEND_SECONDS)).unwrap();
    std::fs::set_permissions(&gsettings, std::fs::Permissions::from_mode(0o755)).unwrap();
    support::migrate_data_home(&root.join(".run/dev-state/data"));
    support::spawn_on_free_port(|port| {
        support::server_command(root, &[&executables])
            .args(["--hermetic", "--port", &port.to_string()])
            .args(support::WEBTRANSPORT_PORT_EPHEMERAL_ARGS)
            .env("DBUS_SYSTEM_BUS_ADDRESS", logind.address())
            .env("DBUS_SESSION_BUS_ADDRESS", gnome.address())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap()
    })
}

async fn sleep_holds(channel: &support::Channel) -> Option<pb::HostSleepHolds> {
    ConnectionServiceClient::new(channel.clone())
        .get_connection_authentication(GetConnectionAuthenticationRequest {})
        .await
        .unwrap()
        .into_inner()
        .sleep_holds
}

async fn wait_for_sleep_holds(
    channel: &support::Channel,
    held: impl Fn(Option<&pb::HostSleepHolds>) -> bool,
) -> Option<pb::HostSleepHolds> {
    let waited = tokio::time::timeout(REPORT_WAIT_MAX, async {
        loop {
            let holds = sleep_holds(channel).await;
            if held(holds.as_ref()) {
                return holds;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await;
    assert!(
        waited.is_ok(),
        "the server never reported the expected hold"
    );
    waited.unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn terminal_input_holds_gnomes_idle_suspend_off_and_the_server_says_the_box_stays_awake_its_delay_after()
 {
    let root = tempfile::tempdir().unwrap();
    let logind = FakeLogind::start(&root.path().join("system-bus")).await;
    let mut gnome = FakeGnomeSession::start(&root.path().join("session-bus")).await;
    let server = start_server(root.path(), &logind, &gnome);
    let channel = support::connect(server.port()).await;
    assert_eq!(
        sleep_holds(&channel).await,
        None,
        "nothing holds a box nobody uses"
    );

    let mut terminal = connect_named_terminal(server.port(), mimux_server::ECHO_TERM).await;
    send_terminal_input(&mut terminal, b"x".to_vec()).await;
    let inhibitor = gnome.inhibitor().await;
    assert_eq!(
        (inhibitor.app_id.as_str(), inhibitor.flags),
        ("mimux", 4),
        "GNOME is asked to hold off suspending alone, so its screen still blanks and locks"
    );
    assert_eq!(inhibitor.reason, "a terminal on this computer is in use");
    assert_eq!(inhibitor.toplevel_xid, 0, "no window asks");
    let held = wait_for_sleep_holds(&channel, |holds| {
        holds.is_some_and(|holds| holds.terminal_in_use_until_unix_millis.is_some())
    })
    .await
    .unwrap();
    assert_eq!(held.agents_working, 0);

    let released_after = gnome.released(&inhibitor).await;
    let released_at = std::time::Instant::now();
    assert!(
        released_after < Duration::from_secs(IDLE_SUSPEND_SECONDS + 3),
        "the hold lasted {released_after:?} past input"
    );
    wait_for_sleep_holds(&channel, |holds| holds.is_none()).await;
    let awake_after_release = released_at.elapsed();
    assert!(
        awake_after_release >= Duration::from_millis(IDLE_SUSPEND_SECONDS * 1000 - 500),
        "GNOME counts its delay again from the hold's end, yet the box was said to stay awake only \
         {awake_after_release:?} after it"
    );
    drop(terminal);
}

#[tokio::test(flavor = "multi_thread")]
async fn terminal_input_at_the_login_screen_holds_a_weak_logind_block_and_the_server_says_the_box_stays_awake_minutes_after()
 {
    let root = tempfile::tempdir().unwrap();
    let mut logind = FakeLogind::start(&root.path().join("system-bus")).await;
    logind.show_login_screen().await;
    let mut gnome = FakeGnomeSession::start(&root.path().join("session-bus")).await;
    let server = start_server(root.path(), &logind, &gnome);
    let channel = support::connect(server.port()).await;

    let mut terminal = connect_named_terminal(server.port(), mimux_server::ECHO_TERM).await;
    let typed_at = jiff::Timestamp::now();
    send_terminal_input(&mut terminal, b"x".to_vec()).await;
    let inhibitor = logind.inhibitor_in_mode("block-weak").await;
    assert_eq!(
        (inhibitor.what.as_str(), inhibitor.who.as_str()),
        ("sleep", "mimux")
    );
    assert_eq!(inhibitor.why, "a terminal on this computer is in use");
    let held = wait_for_sleep_holds(&channel, |holds| {
        holds.is_some_and(|holds| holds.terminal_in_use_until_unix_millis.is_some())
    })
    .await
    .unwrap();
    let until =
        jiff::Timestamp::from_millisecond(held.terminal_in_use_until_unix_millis.unwrap()).unwrap();
    assert!(
        until >= typed_at + jiff::SignedDuration::from_mins(2),
        "a hold the login screen's checks see lasts minutes, yet the box was said to stay awake \
         only until {until}"
    );
    assert!(
        gnome.asked_for_no_inhibitor(),
        "the GNOME session behind the login screen was asked to hold its suspend off"
    );
    drop(terminal);
}
