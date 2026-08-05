//! `mimux-server` process lifecycle, without a browser.
//!
//! These cover what the harness cannot get from the type system: the server
//! releasing its port on shutdown, and startup cleaning up after itself when
//! seeding fails. Data-home removal is not asserted because `TempDir` owns it,
//! and the harness holds the handle for the process's whole life.

use std::time::Duration;

use anyhow::Result;
use mimux_e2e::app::{self, ProfileSeed, ServerOptions};

/// How long the port may stay bound after the process exits.
const PORT_RELEASE_TIMEOUT: Duration = Duration::from_secs(5);

#[tokio::test]
async fn stop_releases_the_port_for_an_immediate_restart() -> Result<()> {
    if let Some(reason) = app::built_app_missing_reason() {
        eprintln!("skipping mimux_server_lifecycle: {reason}");
        return Ok(());
    }

    let port = app::free_port()?;
    let mut first = app::start(ServerOptions {
        port: Some(port),
        ..ServerOptions::default()
    })
    .await?;
    first.stop()?;

    app::wait_for_port_release(port, PORT_RELEASE_TIMEOUT).await?;

    // The point of waiting for exit rather than only signalling: the same port
    // must be bindable immediately afterwards.
    let mut second = app::start(ServerOptions {
        port: Some(port),
        ..ServerOptions::default()
    })
    .await?;
    second.stop()?;
    app::wait_for_port_release(port, PORT_RELEASE_TIMEOUT).await
}

#[tokio::test]
async fn failed_seeding_reports_the_error_and_leaves_nothing_listening() -> Result<()> {
    if let Some(reason) = app::built_app_missing_reason() {
        eprintln!("skipping mimux_server_lifecycle: {reason}");
        return Ok(());
    }

    let port = app::free_port()?;
    // An empty profile name is rejected by the API, so seeding fails after the
    // process is already listening.
    let started = app::start(ServerOptions {
        port: Some(port),
        profile: Some(ProfileSeed {
            profile_name: String::new(),
            project_session_names: Vec::new(),
            all_files_enabled: false,
        }),
        ..ServerOptions::default()
    })
    .await;
    let Err(failure) = started else {
        panic!("seeding an empty profile name must fail");
    };

    let reported = format!("{failure:#}");
    assert!(
        reported.contains("/profiles") && reported.contains("400"),
        "the seeding failure must name the rejected request: {reported}"
    );

    // Startup must not leave the process behind when it gives up.
    app::wait_for_port_release(port, PORT_RELEASE_TIMEOUT).await
}
