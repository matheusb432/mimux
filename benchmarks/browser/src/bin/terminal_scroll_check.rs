//! Checks, in headless Chromium at phone size, that a swipe scrolls a terminal's history by the
//! same number of lines after the terminal loses rows as it did before, against an isolated server
//! whose session prints numbered lines on the main screen, where they become xterm's own history,
//! as a herdr-core session running Claude Code does.
//!
//! The check swipes into the history and back, which leaves xterm remembering the line it last
//! scrolled to, then shortens the page, which fits the terminal to fewer rows and moves the lines
//! that no longer fit into the history, and swipes again.
//!
//! `just e2e-terminal-scroll` builds the debug application and runs it; a failure leaves a
//! screenshot and the server log under `.artifacts/terminal-scroll-check/`.

use std::{
    fs,
    time::{Duration, Instant},
};

use anyhow::{Context as _, Result, bail, ensure};
use mimux_benchmarks::custom_report;
use mimux_browser_benchmarks::{
    app::{self, ProfileFileFilterSeed, ServerOptions, TrackedProjectSeed},
    browser::{self, Engine, PHONE_VIEWPORT},
    handles, terminal,
};
use playwright_rs::protocol::{Locator, Page, Viewport};

const SESSION: &str = "scroll";
const LINE_COUNT: u32 = 300;
/// A finger travel of several scroll ticks, short enough to stay well inside the history.
const SWIPE_DISTANCE_PX: f64 = 96.0;
/// The page height after the page shortens, which leaves the terminal about half its rows.
const SHORT_VIEWPORT_HEIGHT: u32 = 520;
const SETTLE_TIMEOUT: Duration = Duration::from_secs(10);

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
    let artifacts = custom_report::workspace_root()?.join(".artifacts/terminal-scroll-check");
    if artifacts.exists() {
        fs::remove_dir_all(&artifacts)?;
    }
    fs::create_dir_all(&artifacts)?;

    let workspace = tempfile::tempdir()?;
    let mut options = server_options(workspace.path())?;
    options.log_path = Some(artifacts.join("server.log"));
    let server = app::start(options).await?;
    let session = browser::open().await?;
    server.authorize(&session.page).await?;
    let outcome = run(
        &session.page,
        &server.url(&format!("/terminal?term={SESSION}")),
    )
    .await;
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
        "a swipe scrolled the same lines before and after the terminal lost rows, in {:.1?}",
        started.elapsed()
    );
    Ok(())
}

/// One project whose session prints [`LINE_COUNT`] numbered lines and then echoes input.
fn server_options(workspace: &std::path::Path) -> Result<ServerOptions> {
    let project = workspace.join(SESSION);
    fs::create_dir(&project)?;
    let options = ServerOptions::tracked_profile(
        "Scroll",
        vec![TrackedProjectSeed::new(project, "SCR", SESSION, SESSION)],
        ProfileFileFilterSeed::ProfileProjects,
    )?;
    let executable = options
        .multiplexer
        .as_ref()
        .context("tracked projects come with a multiplexer fixture")?
        .directory
        .path()
        .join("tmux");
    let script = fs::read_to_string(&executable)?;
    let attach = format!(
        "  i=1; while [ $i -le {LINE_COUNT} ]; do printf 'line-%d\\r\\n' $i; i=$((i+1)); done\n  exec cat"
    );
    ensure!(
        script.contains("  exec cat"),
        "the tmux fixture attaches with cat"
    );
    fs::write(&executable, script.replace("  exec cat", &attach))?;
    Ok(options)
}

async fn run(page: &Page, url: &str) -> Result<()> {
    page.goto(url, None).await?;
    terminal::expect_output_contains(page, &format!("line-{LINE_COUNT}")).await?;
    let bottom = settled_first_line(page).await?;

    let scrolled = swipe_lines(page).await?;
    ensure!(
        scrolled < 0,
        "a downward swipe at the bottom moved the view by {scrolled} lines instead of into the history"
    );
    swipe(page, -SWIPE_DISTANCE_PX).await?;
    let returned = settled_first_line(page).await?;
    ensure!(
        returned == bottom,
        "swiping back showed line-{returned} first instead of line-{bottom}"
    );

    let rows_before = row_count(page).await?;
    page.set_viewport_size(Viewport {
        width: PHONE_VIEWPORT.width,
        height: SHORT_VIEWPORT_HEIGHT,
    })
    .await?;
    wait_for_fewer_rows(page, rows_before).await?;
    terminal::expect_output_contains(page, &format!("line-{LINE_COUNT}")).await?;

    let scrolled_after = swipe_lines(page).await?;
    ensure!(
        scrolled_after == scrolled,
        "after the terminal lost rows, the same swipe moved the view by {scrolled_after} lines instead of {scrolled}"
    );
    Ok(())
}

/// Swipes down by [`SWIPE_DISTANCE_PX`] and returns how many lines the first visible line moved.
async fn swipe_lines(page: &Page) -> Result<i64> {
    let before = settled_first_line(page).await?;
    swipe(page, SWIPE_DISTANCE_PX).await?;
    let after = settled_first_line(page).await?;
    Ok(i64::from(after) - i64::from(before))
}

/// Drags one touch pointer vertically by `distance_px` through the terminal's production handlers.
async fn swipe(page: &Page, distance_px: f64) -> Result<()> {
    let host = page.locator(handles::TERM_HOST);
    let bounds = host
        .bounding_box()
        .await?
        .context("the terminal has no layout")?;
    let x = bounds.x + bounds.width / 2.0;
    let start_y = bounds.y + bounds.height / 2.0 - distance_px / 2.0;
    dispatch_touch(&host, "pointerdown", x, start_y, 1).await?;
    let steps = 12_u32;
    for step in 1..=steps {
        tokio::time::sleep(Duration::from_millis(16)).await;
        let y = start_y + distance_px * f64::from(step) / f64::from(steps);
        dispatch_touch(&host, "pointermove", x, y, 1).await?;
    }
    dispatch_touch(&host, "pointerup", x, start_y + distance_px, 0).await
}

async fn dispatch_touch(host: &Locator, event: &str, x: f64, y: f64, buttons: i32) -> Result<()> {
    host.dispatch_event(
        event,
        Some(serde_json::json!({
            "pointerId": 1, "pointerType": "touch", "isPrimary": true,
            "clientX": x, "clientY": y, "button": 0, "buttons": buttons,
            "bubbles": true, "cancelable": true
        })),
    )
    .await?;
    Ok(())
}

fn row_locator(page: &Page) -> Locator {
    terminal::rows(page).locator(":scope > div")
}

async fn row_count(page: &Page) -> Result<usize> {
    Ok(row_locator(page).count().await?)
}

async fn wait_for_fewer_rows(page: &Page, rows_before: usize) -> Result<()> {
    let deadline = Instant::now() + SETTLE_TIMEOUT;
    loop {
        let rows = row_count(page).await?;
        if rows < rows_before {
            return Ok(());
        }
        if Instant::now() >= deadline {
            bail!("the terminal kept {rows} rows after the page shortened");
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// The number of the first visible numbered line, once it stays the same across two reads.
async fn settled_first_line(page: &Page) -> Result<u32> {
    let deadline = Instant::now() + SETTLE_TIMEOUT;
    let mut previous = None;
    loop {
        tokio::time::sleep(Duration::from_millis(150)).await;
        let first = first_line(page).await?;
        if first.is_some() && first == previous {
            return first.context("the terminal shows no numbered line");
        }
        if Instant::now() >= deadline {
            bail!("the terminal's first visible line did not settle: {first:?}");
        }
        previous = first;
    }
}

async fn first_line(page: &Page) -> Result<Option<u32>> {
    let rows = row_locator(page).all_inner_texts().await?;
    Ok(rows
        .iter()
        .find_map(|row| row.trim().strip_prefix("line-")?.parse().ok()))
}
