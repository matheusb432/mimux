//! Checks, in headless Chromium at phone size, that keys typed while a terminal's stream cannot
//! take them reach its session once each, against an isolated server whose session echoes what it
//! receives, behind the UDP relay that pauses or abandons the stream connection: typed as the page
//! returns to a connection that closed while it was hidden, while the tab reconnects after a loss,
//! as the page returns to a connection that answers late, and as it returns to one that never
//! answers again.
//!
//! `just e2e-terminal-input` builds the debug application and runs it; a failure leaves a
//! screenshot and the server log under `.artifacts/terminal-input-check/`.

use std::{
    fs,
    time::{Duration, Instant},
};

use anyhow::{Result, bail, ensure};
use mimux_benchmarks::custom_report;
use mimux_browser_benchmarks::{
    app::{self, ProfileFileFilterSeed, ServerOptions, ServerProcess, TrackedProjectSeed},
    browser::{self, Engine},
    handles, terminal,
};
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
/// Bounds the wait for the app to keep a device credential of its own.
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

/// One project whose session echoes what it receives, behind the stream relay.
fn server_options(workspace: &std::path::Path) -> Result<ServerOptions> {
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
    keep_device_credential(page, server).await?;
    page.goto(&server.url(&format!("/terminal?term={SESSION}")), None)
        .await?;
    playwright_rs::expect(page.locator(handles::TERM_HOST))
        .to_be_visible()
        .await?;
    type_keys(page, "attached").await?;
    terminal::expect_output_contains(page, "attached").await?;
    for (index, interruption) in Interruption::ALL.into_iter().enumerate() {
        let keys = format!("typed{index}keys");
        interrupt(page, server, interruption, &keys).await?;
        expect_once(page, &keys)
            .await
            .map_err(|error| error.context(format!("{interruption:?}")))?;
    }
    Ok(())
}

/// Waits for the app to keep a device credential of its own. An app that starts with only its
/// pairing cookie pairs again for one and revokes the cookie's pairing, which ends the streams it
/// opened meanwhile, so a terminal opened at once could fail before its server's hello.
async fn keep_device_credential(page: &Page, server: &ServerProcess) -> Result<()> {
    page.goto(&server.url("/"), None).await?;
    let deadline = Instant::now() + CREDENTIAL_WAIT;
    while !page
        .evaluate::<(), bool>(
            "() => localStorage.getItem('mimux.device.credential') !== null",
            None,
        )
        .await?
    {
        if Instant::now() >= deadline {
            bail!("the app kept no device credential within {CREDENTIAL_WAIT:?}");
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    Ok(())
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
