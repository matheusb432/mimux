//! Checks, in headless Chromium at phone size, that keys typed while a terminal's stream cannot
//! take them reach its session once each, against an isolated server whose session echoes what it
//! receives, behind the UDP relay that pauses or abandons the stream connection: typed as the page
//! returns to a connection that closed while it was hidden, while the tab reconnects after a loss,
//! as the page returns to a connection that answers late, and as it returns to one that never
//! answers again. Its first terminal opens while the app swaps its pairing cookie for a device
//! credential of its own, after another app's terminal opened on the cookie alone while its pairing
//! check failed.
//!
//! `just e2e-terminal-input` builds the debug application and runs it; a failure leaves a
//! screenshot and the server log under `.artifacts/terminal-input-check/`.

use std::{
    fs,
    path::Path,
    time::{Duration, Instant},
};

use anyhow::{Context as _, Result, bail, ensure};
use mimux_benchmarks::custom_report;
use mimux_browser_benchmarks::{
    app::{self, ProfileFileFilterSeed, ServerOptions, ServerProcess, TrackedProjectSeed},
    browser::{self, Engine},
    handles, terminal,
};
use mimux_client::{MimuxClient, request};
use mimux_wire::pb;
use playwright_rs::protocol::{FilterOptions, Page};

const SESSION: &str = "input";
/// Bounds the wait for a key to come back from the session after a reconnect.
const ECHO_WAIT: Duration = Duration::from_secs(15);
/// How long a key that came back once is watched for a second copy.
const DUPLICATE_WATCH: Duration = Duration::from_secs(2);
/// How long the relay holds every datagram while the tab reconnects after a loss.
const RECONNECT_PAUSE: Duration = Duration::from_secs(3);
/// How long the relay holds every datagram as the page returns, longer than a return waits for
/// its connection to answer.
const LATE_ANSWER_PAUSE: Duration = Duration::from_millis(850);
/// The app's pairing checks.
const PAIRING_CHECK: &str = "**/mimux.v1.ConnectionService/GetConnectionAuthentication";
const PAIRING_CHECK_PATH: &str = "/mimux.v1.ConnectionService/GetConnectionAuthentication";
/// Bounds the wait for the app to check its pairing again by itself.
const CHECK_AGAIN_WAIT: Duration = Duration::from_secs(60);
/// How long the pairing is watched once a check passed, longer than a swap takes.
const REVOCATION_WATCH: Duration = Duration::from_secs(2);
/// Bounds how long a terminal may stay connecting while the pairing check fails, past the app's
/// own bound on holding it.
const HOLD_WAIT: Duration = Duration::from_secs(15);
/// Bounds the wait for the app to swap its pairing cookie for a device credential of its own.
const CREDENTIAL_WAIT: Duration = Duration::from_secs(15);

#[derive(Clone, Copy, Debug)]
enum Interruption {
    ClosedWhileHidden,
    LostWhileShown,
    LateOnReturn,
    AbandonedOnReturn,
}

impl Interruption {
    const ALL: [Self; 4] = [
        Self::ClosedWhileHidden,
        Self::LostWhileShown,
        Self::LateOnReturn,
        Self::AbandonedOnReturn,
    ];
}

#[tokio::main]
async fn main() -> Result<()> {
    if let Some(reason) = app::built_app_missing_reason() {
        bail!(reason);
    }
    ensure!(
        Engine::from_env()? == Engine::Chromium,
        "the check needs Chromium: terminals stream over WebTransport"
    );
    let started = Instant::now();
    let artifacts = custom_report::workspace_root()?.join(".artifacts/terminal-input-check");
    if artifacts.exists() {
        fs::remove_dir_all(&artifacts)?;
    }
    fs::create_dir_all(&artifacts)?;

    let workspace = tempfile::tempdir()?;
    let mut options = server_options(workspace.path())?;
    options.log_path = Some(artifacts.join("server.log"));
    let server = app::start(options).await?;
    let outcome = run_while_the_pairing_check_fails(&server, &artifacts).await;
    if outcome.is_err() {
        drop(server);
        return outcome;
    }
    let session = browser::open().await?;
    session
        .page
        .add_init_script(include_str!("terminal_stream_report/observe.js"))
        .await?;
    server.authorize(&session.page).await?;
    let outcome = run(&session.page, &server).await;
    if outcome.is_err() {
        let _ = session
            .page
            .screenshot_to_file(&artifacts.join("failure.png"), None)
            .await;
    }
    let closed = session.close().await;
    drop(server);
    outcome?;
    closed?;
    println!(
        "keys typed across {} interruptions reached the session once each, in {:.1?}",
        Interruption::ALL.len(),
        started.elapsed()
    );
    Ok(())
}

/// Opens a terminal in an app that holds only its pairing cookie while its pairing check fails.
async fn run_while_the_pairing_check_fails(server: &ServerProcess, artifacts: &Path) -> Result<()> {
    // Routes see the page's requests only while no service worker forwards them.
    let session = browser::open_with(|options| options.service_workers("block".to_owned())).await?;
    server.authorize(&session.page).await?;
    let outcome = open_terminal_while_the_pairing_check_fails(&session.page, server).await;
    if outcome.is_err() {
        let _ = session
            .page
            .screenshot_to_file(&artifacts.join("failure-pairing-check.png"), None)
            .await;
    }
    let closed = session.close().await;
    outcome?;
    closed?;
    Ok(())
}

/// Every pairing check fails until the terminal attached through the cookie alone; the checks
/// then pass, and the app leaves the cookie's pairing, which carries the terminal, alone.
async fn open_terminal_while_the_pairing_check_fails(
    page: &Page,
    server: &ServerProcess,
) -> Result<()> {
    let client = server.client().await?;
    let cookie_devices = paired_devices(&client).await?;
    ensure!(
        !cookie_devices.is_empty(),
        "the app's cookie names no paired device"
    );
    page.route(
        PAIRING_CHECK,
        |route| async move { route.abort(None).await },
    )
    .await?;
    page.goto(&server.url(&format!("/terminal?term={SESSION}")), None)
        .await?;
    let connecting = page.locator(".terminal-connection-progress");
    playwright_rs::expect(connecting.clone())
        .with_timeout(HOLD_WAIT)
        .to_be_visible()
        .await?;
    playwright_rs::expect(connecting)
        .with_timeout(HOLD_WAIT)
        .to_be_hidden()
        .await?;
    type_keys(page, "cookie only").await?;
    terminal::expect_output_contains(page, "cookie only").await?;

    let (passed, mut checks) = tokio::sync::watch::channel(false);
    page.on_response(move |response| {
        if response.url().ends_with(PAIRING_CHECK_PATH) {
            passed.send_replace(true);
        }
        std::future::ready(Ok(()))
    })
    .await?;
    page.unroute(PAIRING_CHECK).await?;
    tokio::time::timeout(CHECK_AGAIN_WAIT, checks.wait_for(|passed| *passed))
        .await
        .context("the app did not check its pairing again")??;
    tokio::time::sleep(REVOCATION_WATCH).await;
    ensure!(
        paired_devices(&client).await? == cookie_devices,
        "the app replaced the pairing its open streams ride on"
    );
    type_keys(page, "still attached").await?;
    terminal::expect_output_contains(page, "still attached").await
}

/// One project whose session echoes what it receives, behind the stream relay.
fn server_options(workspace: &Path) -> Result<ServerOptions> {
    let project = workspace.join(SESSION);
    fs::create_dir(&project)?;
    let mut options = ServerOptions::tracked_profile(
        "Input",
        vec![TrackedProjectSeed::new(project, "INP", SESSION, SESSION)],
        ProfileFileFilterSeed::ProfileProjects,
    )?;
    options.stream_network = true;
    Ok(options)
}

async fn run(page: &Page, server: &ServerProcess) -> Result<()> {
    open_first_terminal(page, server).await?;
    for (index, interruption) in Interruption::ALL.into_iter().enumerate() {
        let keys = format!("typed{index}keys");
        interrupt(page, server, interruption, &keys).await?;
        expect_once(page, &keys)
            .await
            .map_err(|error| error.context(format!("{interruption:?}")))?;
    }
    Ok(())
}

/// Opens the app's first terminal while it holds only its pairing cookie, which it swaps for a
/// device credential of its own, revoking the cookie's pairing and ending what opened under it.
/// The relay holds the stream's datagrams until that revocation, so no terminal could get its
/// server's hello under the revoked pairing.
async fn open_first_terminal(page: &Page, server: &ServerProcess) -> Result<()> {
    let client = server.client().await?;
    let cookie_devices = paired_devices(&client).await?;
    ensure!(
        !cookie_devices.is_empty(),
        "the app's cookie names no paired device"
    );
    server.pause_streams(CREDENTIAL_WAIT)?;
    page.goto(&server.url(&format!("/terminal?term={SESSION}")), None)
        .await?;
    let deadline = Instant::now() + CREDENTIAL_WAIT;
    while paired_devices(&client)
        .await?
        .iter()
        .any(|device| cookie_devices.contains(device))
    {
        ensure!(
            Instant::now() < deadline,
            "the app did not revoke its cookie's pairing within {CREDENTIAL_WAIT:?}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    server.pause_streams(Duration::ZERO)?;
    playwright_rs::expect(page.locator(handles::TERM_HOST))
        .to_be_visible()
        .await?;
    type_keys(page, "attached").await?;
    terminal::expect_output_contains(page, "attached").await
}

async fn paired_devices(client: &MimuxClient) -> Result<Vec<String>> {
    Ok(client
        .connections()
        .list_paired_devices(request(pb::ListPairedDevicesRequest {}))
        .await?
        .into_inner()
        .devices
        .into_iter()
        .map(|device| device.device_id)
        .collect())
}

/// Interrupts the stream as `interruption` says and types `keys` while it cannot take them.
async fn interrupt(
    page: &Page,
    server: &ServerProcess,
    interruption: Interruption,
    keys: &str,
) -> Result<()> {
    match interruption {
        Interruption::ClosedWhileHidden => {
            hide(page, "window.mimuxStreamBenchmark.disconnect()").await?;
            return_and_type(page, keys).await
        }
        Interruption::LostWhileShown => {
            server.pause_streams(RECONNECT_PAUSE)?;
            page.evaluate_expression("window.mimuxStreamBenchmark.disconnect()")
                .await?;
            let reconnecting = page
                .locator(".terminal-connection-progress")
                .filter(FilterOptions::default().has_text("Reconnecting"));
            playwright_rs::expect(reconnecting).to_be_visible().await?;
            type_keys(page, keys).await
        }
        Interruption::LateOnReturn => {
            server.pause_streams(LATE_ANSWER_PAUSE)?;
            hide(page, "undefined").await?;
            return_and_type(page, keys).await
        }
        Interruption::AbandonedOnReturn => {
            server.abandon_stream_connection()?;
            hide(page, "undefined").await?;
            return_and_type(page, keys).await
        }
    }
}

/// Hides the page as a phone's app switch does, runs `then`, and waits as a short switch would.
async fn hide(page: &Page, then: &str) -> Result<()> {
    page.evaluate_expression(&format!("window.mimuxStreamBenchmark.hide(); {then}"))
        .await?;
    tokio::time::sleep(Duration::from_millis(250)).await;
    Ok(())
}

/// Shows the page again and types `keys` in the same task, before any stream could answer.
async fn return_and_type(page: &Page, keys: &str) -> Result<()> {
    page.locator(handles::TERM_HOST)
        .evaluate::<bool, _>(
            "(host, keys) => { delete document.hidden; document.dispatchEvent(new Event('visibilitychange')); host.__mimuxTerminal.input(keys); return true; }",
            Some(keys),
        )
        .await?;
    Ok(())
}

async fn type_keys(page: &Page, keys: &str) -> Result<()> {
    page.locator(handles::TERM_HOST)
        .evaluate::<bool, _>(
            "(host, keys) => { host.__mimuxTerminal.input(keys); return true; }",
            Some(keys),
        )
        .await?;
    Ok(())
}

/// Waits for `keys` to come back from the session, then checks it never comes back twice.
async fn expect_once(page: &Page, keys: &str) -> Result<()> {
    let deadline = Instant::now() + ECHO_WAIT;
    while occurrences(page, keys).await? == 0 {
        if Instant::now() >= deadline {
            bail!("{keys} never reached the session within {ECHO_WAIT:?}");
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    tokio::time::sleep(DUPLICATE_WATCH).await;
    let count = occurrences(page, keys).await?;
    ensure!(count == 1, "{keys} reached the session {count} times");
    Ok(())
}

async fn occurrences(page: &Page, keys: &str) -> Result<usize> {
    let text = terminal::rows(page)
        .text_content()
        .await?
        .unwrap_or_default();
    Ok(text.matches(keys).count())
}
