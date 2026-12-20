//! Two installed boxes that share a workspace, whose servers reach each other through a fake `ssh`
//! that runs the remote command, the real `mimux workspace watch`, as the other box would.

use std::{fs, time::Duration};

use serde_json::Value;
use sqlx::Connection as _;

use crate::support::{Fixture, TestResult, eventually};

#[path = "../../mimux-server/tests/support/fake_logind.rs"]
#[allow(
    clippy::unwrap_used,
    dead_code,
    reason = "a fixture of the server's tests, which use all of it"
)]
mod fake_logind;

const DATABASE: &str = "xdg-data/mimux/mimux.db";
/// Bounds each wait for a server to reach the state a test expects.
const STATE_WAIT_MAX: Duration = Duration::from_secs(20);

/// A box named `name` that knows `host`, and reaches no other.
fn named_box(name: &str, host: Option<&str>) -> TestResult<Fixture> {
    let fixture = Fixture::new()?;
    fs::write(
        fixture.path("xdg-config/mimux/config.toml"),
        format!(
            "[remote]\nname = \"{name}\"\nhosts = {:?}\n",
            host.as_slice()
        ),
    )?;
    fixture.install("ssh", "exit 255\n")?;
    Ok(fixture)
}

/// Gives `watcher` a copy of the workspace of `announcer`, whose server is stopped, and joins it to
/// `announcer_name`, as a first merge leaves them.
async fn share_workspace(
    announcer: &Fixture,
    announcer_name: &str,
    watcher: &Fixture,
) -> TestResult {
    let mut database = connect(&announcer.path(DATABASE)).await?;
    sqlx::query("PRAGMA wal_checkpoint(TRUNCATE)")
        .execute(&mut database)
        .await?;
    database.close().await?;
    fs::create_dir_all(watcher.path("xdg-data/mimux"))?;
    fs::copy(announcer.path(DATABASE), watcher.path(DATABASE))?;
    let mut database = connect(&watcher.path(DATABASE)).await?;
    sqlx::query("INSERT INTO replica_peer (peer_machine, sync_rev, joined_at) VALUES (?1, 0, 0)")
        .bind(announcer_name)
        .execute(&mut database)
        .await?;
    database.close().await?;
    Ok(())
}

async fn connect(database: &std::path::Path) -> sqlx::Result<sqlx::SqliteConnection> {
    sqlx::SqliteConnection::connect_with(
        &sqlx::sqlite::SqliteConnectOptions::new().filename(database),
    )
    .await
}

#[test]
fn a_box_about_to_sleep_hears_that_the_box_that_follows_it_took_its_announcement() -> TestResult {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()?;
    let announcer = named_box("announcer", None)?;
    let watcher = named_box("watcher", Some("announcer"))?;
    drop(announcer.start_server()?);
    runtime.block_on(share_workspace(&announcer, "announcer", &watcher))?;
    let mut logind = runtime.block_on(fake_logind::FakeLogind::start(
        &announcer.path("system-bus"),
    ));
    let announcing = announcer.start_server_on_system_bus(logind.address())?;
    let machine_held = runtime.block_on(logind.delay_inhibitor());
    watcher.install("ssh", &announcer.ssh_login(announcing.port)?)?;
    let watching = watcher.start_server()?;
    eventually(STATE_WAIT_MAX, || {
        let status = watcher.mimux(watching.port, &["workspace", "status", "--json"])?;
        let status: Value = serde_json::from_slice(&status.stdout)?;
        Ok((status["peers"][0]["state"] == "synced").then_some(()))
    })?;

    runtime.block_on(logind.prepare_for_sleep(true));
    runtime.block_on(machine_held.released());

    let logged: Value = eventually(STATE_WAIT_MAX, || {
        Ok(fs::read_to_string(announcer.log_path())?
            .lines()
            .filter_map(|line| serde_json::from_str::<Value>(line).ok())
            .map(|event| event["fields"].clone())
            .find(|fields| fields["elapsed_ms"].is_u64() && fields["peers_told"].is_u64()))
    })?;
    // The summary also depends on delivery to clients outside the workspace watch.
    assert_eq!(logged["peers_told"], 1, "{logged}");
    for field in [
        "peers_unconfirmed",
        "peers_silent",
        "peers_gone",
        "peers_absent",
    ] {
        assert_eq!(logged[field], 0, "{logged}");
    }
    Ok(())
}
