//! Checks, in headless Chromium at phone size, that a shown terminal comes back by itself once the
//! app's stream session opens again after failing long enough for the terminal to spend its
//! tries, against an isolated server whose session echoes what it receives: the app's stream
//! bootstraps fail from the moment its stream session closes until the terminal says it stopped
//! trying, and once they answer again the terminal attaches and echoes without a reload, a page
//! return, or being shown again. Before that, the app reloads with a stale name stored for its
//! box and learns the box's name only once its terminal shows, so it refreshes in place as after a
//! move to another box.
//!
//! `just e2e-terminal-recovery` builds the debug application and runs it; a failure leaves a
//! screenshot and the server log under `.artifacts/terminal-recovery-check/`.

use std::{
    fs,
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU32, Ordering},
    },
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

const SESSION: &str = "recovery";
/// The app's stream session bootstraps.
const BOOTSTRAP: &str = "**/mimux.v1.ConnectionService/OpenStreamConnection";
/// The app's pairing checks, whose answers name the box.
const PAIRING_CHECK: &str = "**/mimux.v1.ConnectionService/GetConnectionAuthentication";
/// Where the app keeps the boxes it knows, one per line: the box's origin, then its name.
const BOXES_KEY: &str = "mimux.boxes.v1";
const STALE_BOX_NAME: &str = "stale";
/// Bounds the first terminal's attachment, which waits for the app's own device credential.
const ATTACH_WAIT: Duration = Duration::from_secs(30);
/// Bounds how long the terminal may take to spend its tries while no stream session opens.
const TRIES_SPENT_WAIT: Duration = Duration::from_secs(120);
/// Bounds the terminal's return once bootstraps answer again: the app's feeds retry within their
/// longest delay and the session's open backoff.
const RETURN_WAIT: Duration = Duration::from_secs(45);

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
    let artifacts = custom_report::workspace_root()?.join(".artifacts/terminal-recovery-check");
    if artifacts.exists() {
        fs::remove_dir_all(&artifacts)?;
    }
    fs::create_dir_all(&artifacts)?;

    let workspace = tempfile::tempdir()?;
    let mut options = server_options(workspace.path())?;
    options.log_path = Some(artifacts.join("server.log"));
    let server = app::start(options).await?;
    // Routes see the page's requests only while no service worker forwards them.
    let session = browser::open_with(|options| options.service_workers("block".to_owned())).await?;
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
    let returned_after = outcome?;
    closed?;
    println!(
        "the terminal that spent its tries attached again {returned_after:.1?} after stream \
         sessions opened again, in {:.1?}",
        started.elapsed()
    );
    Ok(())
}

/// One project whose session echoes what it receives.
fn server_options(workspace: &Path) -> Result<ServerOptions> {
    let project = workspace.join(SESSION);
    fs::create_dir(&project)?;
    ServerOptions::tracked_profile(
        "Recovery",
        vec![TrackedProjectSeed::new(project, "REC", SESSION, SESSION)],
        ProfileFileFilterSeed::ProfileProjects,
    )
}

/// Returns how long after bootstraps answered again the terminal echoed.
async fn run(page: &Page, server: &ServerProcess) -> Result<Duration> {
    page.goto(&server.url(&format!("/terminal?term={SESSION}")), None)
        .await?;
    playwright_rs::expect(page.locator(handles::TERM_HOST))
        .with_timeout(ATTACH_WAIT)
        .to_be_visible()
        .await?;
    expect_echo(page, "attached", ATTACH_WAIT).await?;
    reload_under_a_stale_box_name(page).await?;

    let refused = Arc::new(AtomicU32::new(0));
    let counter = Arc::clone(&refused);
    page.route(BOOTSTRAP, move |route| {
        counter.fetch_add(1, Ordering::Relaxed);
        async move { route.abort(None).await }
    })
    .await?;
    page.evaluate_expression("window.mimuxStreamBenchmark.disconnect()")
        .await?;
    let tries_spent = page
        .locator(".terminal-connection-recovery")
        .filter(FilterOptions::default().has_text("tries"));
    playwright_rs::expect(tries_spent.clone())
        .with_timeout(TRIES_SPENT_WAIT)
        .to_be_visible()
        .await?;
    ensure!(
        refused.load(Ordering::Relaxed) > 0,
        "the terminal spent its tries without a stream bootstrap failing"
    );

    page.unroute(BOOTSTRAP).await?;
    let answering = Instant::now();
    playwright_rs::expect(tries_spent)
        .with_timeout(RETURN_WAIT)
        .to_be_hidden()
        .await?;
    expect_echo(
        page,
        "returned",
        RETURN_WAIT.saturating_sub(answering.elapsed()),
    )
    .await?;
    Ok(answering.elapsed())
}

/// Reloads the app with a stale name stored for its box, holding its pairing checks until the
/// terminal shows, so the app learns the box's name after the terminal started and refreshes in
/// place as after a move to another box.
async fn reload_under_a_stale_box_name(page: &Page) -> Result<()> {
    page.evaluate_expression(&format!(
        "localStorage.setItem('{BOXES_KEY}', localStorage.getItem('{BOXES_KEY}').split('\\n')\
         .map((line) => line.split(' ')[0] + ' {STALE_BOX_NAME}').join('\\n'))"
    ))
    .await?;
    let held_until_shown = Arc::new(AtomicBool::new(true));
    let shown = Arc::clone(&held_until_shown);
    let watched = page.clone();
    page.route(PAIRING_CHECK, move |route| {
        let shown = Arc::clone(&shown);
        let watched = watched.clone();
        async move {
            let terminal_shown = playwright_rs::expect(watched.locator(handles::TERM_HOST))
                .with_timeout(ATTACH_WAIT)
                .to_be_visible()
                .await
                .is_ok();
            if !terminal_shown {
                shown.store(false, Ordering::Relaxed);
            }
            route.continue_(None).await
        }
    })
    .await?;
    page.reload(None).await?;
    expect_echo(page, "reloaded", ATTACH_WAIT).await?;
    page.unroute(PAIRING_CHECK).await?;
    ensure!(
        held_until_shown.load(Ordering::Relaxed),
        "the app showed no terminal before its pairing check answered"
    );
    let boxes: String = page
        .evaluate_value(&format!("localStorage.getItem('{BOXES_KEY}')"))
        .await?;
    ensure!(
        !boxes.contains(STALE_BOX_NAME),
        "the app kept the stale name of its box: {boxes}"
    );
    Ok(())
}

/// Types `keys` until the session echoes them, since keys typed while the terminal cannot take
/// them may be dropped, and the terminal may not be there yet, as while the app starts.
async fn expect_echo(page: &Page, keys: &str, wait: Duration) -> Result<()> {
    let deadline = Instant::now() + wait;
    loop {
        if type_keys(page, keys).await.is_ok() && echoed(page, keys).await? {
            return Ok(());
        }
        if Instant::now() >= deadline {
            bail!("{keys} never came back from the session within {wait:?}");
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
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

async fn echoed(page: &Page, keys: &str) -> Result<bool> {
    Ok(terminal::rows(page)
        .text_content()
        .await
        .ok()
        .flatten()
        .is_some_and(|rows| rows.contains(keys)))
}
