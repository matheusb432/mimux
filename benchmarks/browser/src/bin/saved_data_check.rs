//! Checks, in headless Chromium at phone size, that the phone app says how long ago the saved data
//! it shows was saved. Against an isolated server, the app saves the workspace while its clock
//! reads two days and three hours ago, then launches again at the present while the server answers
//! nothing, its calls refused and its streams paused: the status mark's label says the data was
//! saved two days ago, and its details say when, with the date. Once the server answers again and
//! the user retries, the mark leaves, since the app shows current data. Each runs in English and in
//! Brazilian Portuguese; in English, once every feed has answered, the server goes silent again and
//! the status reports no saved data, since the screen shows what the server last sent.
//!
//! `just e2e-saved-data` builds the debug application and runs it; it writes a screenshot of each
//! state, and of the page on failure, under the directory its first argument names,
//! `.artifacts/saved-data-check/` by default.

use std::{
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use anyhow::{Context as _, Result, bail, ensure};
use mimux_benchmarks::custom_report;
use mimux_browser_benchmarks::{
    app::{self, ServerOptions, ServerProcess},
    browser::{self, Engine, Session},
};
use playwright_rs::{
    expect,
    protocol::{AriaRole, ClockInstallOptions, GetByRoleOptions, Locator, Page},
};

/// The local storage key of the app's workspace snapshot.
const SNAPSHOT_STORAGE_KEY: &str = "mimux.snapshot.workspace";
/// Every gRPC-web call, whose paths name a versioned service such as `mimux.v1.ProfileService`,
/// unlike the application shell's files.
const SERVER_CALLS: &str = "**/*.v1.*/*";
/// How far back the app's clock reads while it saves the workspace: two days and three hours.
const SAVED_AGO: Duration = Duration::from_hours(2 * 24 + 3);
/// Covers the app's first answers and its snapshot's write a few seconds after them.
const SNAPSHOT_WRITTEN_MAX: Duration = Duration::from_secs(30);
/// Covers a launch from the snapshot and the status mark's delay before it shows a first check.
const STATUS_SHOWN_MAX: Duration = Duration::from_secs(30);
/// Covers a retry reaching the server again and the app replacing its saved data.
const RECOVERED_MAX: Duration = Duration::from_secs(45);
/// Covers the details showing a successful retry before they close themselves.
const DETAILS_CLOSED_MAX: Duration = Duration::from_secs(10);
/// Outlasts the longest wait of the app's feeds before they reopen their streams, so each has
/// answered once the server answers again.
const FEEDS_ANSWERED_WAIT: Duration = Duration::from_secs(35);
/// Covers the app noticing that the server stopped answering.
const SILENCE_NOTICED_MAX: Duration = Duration::from_secs(90);
/// Holds the app's streams for longer than the check lasts, until it resumes them.
const STREAMS_PAUSED: Duration = Duration::from_secs(600);
/// Outlasts the dialog's opening transition, so screenshots show it settled.
const DIALOG_SETTLE: Duration = Duration::from_millis(600);

/// The language the browser asks the app for, with what the app says in it.
struct Words {
    /// Names the screenshots; empty for English.
    suffix: &'static str,
    browser_locale: &'static str,
    /// What the status mark's label says of the saved data.
    label_age: &'static str,
    /// Whether the run checks that a silence after every feed answered reports no saved data.
    checks_later_silence: bool,
    /// The saved-data block's heading in the details.
    saved_title: &'static str,
    /// Matches the details' sentence saying when, on another day, the data was saved.
    saved_at: &'static str,
    retry: &'static str,
}

const ENGLISH: Words = Words {
    suffix: "",
    browser_locale: "en-US",
    label_age: "Showing data saved 2 days ago",
    checks_later_silence: true,
    saved_title: "Showing saved data",
    saved_at: r"Saved \S.* at \S.*, 2 days ago\.",
    retry: "Retry",
};

const BRAZILIAN_PORTUGUESE: Words = Words {
    suffix: "-pt-br",
    browser_locale: "pt-BR",
    label_age: "Mostrando dados salvos há 2 dias",
    checks_later_silence: false,
    saved_title: "Mostrando dados salvos",
    saved_at: r"Salvos em \S.* às \S.*, há 2 dias\.",
    retry: "Tentar novamente",
};

#[tokio::main]
async fn main() -> Result<()> {
    if let Some(reason) = app::built_app_missing_reason() {
        bail!(reason);
    }
    ensure!(
        Engine::from_env()? == Engine::Chromium,
        "the check needs Chromium: the app's feeds reach it over WebTransport"
    );
    let started = Instant::now();
    let artifacts = match std::env::args_os().nth(1) {
        Some(directory) => PathBuf::from(directory),
        None => custom_report::workspace_root()?.join(".artifacts/saved-data-check"),
    };
    fs::create_dir_all(&artifacts)?;
    // The app trades its pairing cookie for a device credential, which revokes the cookie's
    // pairing, so each browser pairs with a server of its own.
    run_with_server(&artifacts, &ENGLISH).await?;
    run_with_server(&artifacts, &BRAZILIAN_PORTUGUESE).await?;
    println!(
        "the app said how long ago its saved data was saved and dropped it once the server answered, in {:.1?}; screenshots in {}",
        started.elapsed(),
        artifacts.display()
    );
    Ok(())
}

async fn run_with_server(artifacts: &Path, words: &Words) -> Result<()> {
    let server = app::start(ServerOptions {
        stream_network: true,
        log_path: Some(artifacts.join(format!("server{}.log", words.suffix))),
        ..ServerOptions::default()
    })
    .await?;
    let session = browser::open_with(|options| {
        options
            .locale(words.browser_locale.to_owned())
            // The check refuses the server's calls through the page's routes, which see the
            // page's own requests only while no service worker forwards them.
            .service_workers("block".to_owned())
    })
    .await?;
    server.authorize(&session.page).await?;
    let outcome = journey(&server, &session, artifacts, words).await;
    if outcome.is_err() {
        let failure = artifacts.join(format!("failure{}.png", words.suffix));
        let _ = session.page.screenshot_to_file(&failure, None).await;
    }
    let closed = session.close().await;
    outcome?;
    closed
}

async fn journey(
    server: &ServerProcess,
    session: &Session,
    artifacts: &Path,
    words: &Words,
) -> Result<()> {
    let page = &session.page;
    let clock = session.context.clock();
    let now_unix_ms = unix_ms_now()?;
    let saved_unix_ms = now_unix_ms - u64::try_from(SAVED_AGO.as_millis())?;
    clock
        .install(ClockInstallOptions::default().time(saved_unix_ms))
        .await?;
    page.goto(&server.url("/"), None).await?;
    wait_for_snapshot(session).await?;
    expect(status_mark(page))
        .to_be_hidden()
        .await
        .context("the app shows current data while the server answers")?;

    silence_server(server, session).await?;
    clock.set_system_time(unix_ms_now()?).await?;
    page.reload(None).await?;
    let mark = status_mark(page);
    expect(mark.clone())
        .with_timeout(STATUS_SHOWN_MAX)
        .to_have_attribute_regex("aria-label", words.label_age)
        .await
        .context("the status mark's label says how long ago the shown data was saved")?;
    page.screenshot_to_file(
        &artifacts.join(format!("saved-data-mark{}.png", words.suffix)),
        None,
    )
    .await?;
    mark.click(None).await?;
    let saved = page.locator(".connection-status-saved");
    expect(saved.clone())
        .to_contain_text(words.saved_title)
        .await
        .context("the details say the screen shows saved data")?;
    expect(saved)
        .to_contain_text_regex(words.saved_at)
        .await
        .context("the details say on which day and how long ago the data was saved")?;
    tokio::time::sleep(DIALOG_SETTLE).await;
    page.screenshot_to_file(
        &artifacts.join(format!("saved-data-details{}.png", words.suffix)),
        None,
    )
    .await?;

    session.context.unroute(SERVER_CALLS).await?;
    server.pause_streams(Duration::ZERO)?;
    retry_until_answered(page, words).await?;
    page.screenshot_to_file(
        &artifacts.join(format!("current-data{}.png", words.suffix)),
        None,
    )
    .await?;
    if words.checks_later_silence {
        later_silence_reports_no_saved_data(server, session, artifacts).await?;
    }
    Ok(())
}

fn status_mark(page: &Page) -> Locator {
    page.locator("[data-testid=\"connection-status\"]")
}

/// Refuses the server's calls and pauses its streams, so the app hears nothing from it.
async fn silence_server(server: &ServerProcess, session: &Session) -> Result<()> {
    session
        .context
        .route(SERVER_CALLS, |route| async move { route.abort(None).await })
        .await?;
    server.pause_streams(STREAMS_PAUSED)
}

/// Checks that once every feed has answered, a silence of the server reports no saved data.
async fn later_silence_reports_no_saved_data(
    server: &ServerProcess,
    session: &Session,
    artifacts: &Path,
) -> Result<()> {
    let page = &session.page;
    // The feeds reopen their streams on their own backoff, which the page does not show.
    tokio::time::sleep(FEEDS_ANSWERED_WAIT).await;
    silence_server(server, session).await?;
    let mark = status_mark(page);
    expect(mark.clone())
        .with_timeout(SILENCE_NOTICED_MAX)
        .to_be_visible()
        .await
        .context("the status mark reports the server's silence")?;
    expect(mark.clone())
        .not()
        .to_have_attribute_regex("aria-label", "Showing data saved")
        .await
        .context("the status mark's label reports no saved data after every feed answered")?;
    mark.click(None).await?;
    expect(page.locator(".connection-status-details"))
        .to_be_visible()
        .await?;
    expect(page.locator(".connection-status-saved"))
        .to_have_count(0)
        .await
        .context("the details report no saved data after every feed answered")?;
    tokio::time::sleep(DIALOG_SETTLE).await;
    page.screenshot_to_file(&artifacts.join("later-silence.png"), None)
        .await?;
    Ok(())
}

/// Waits until the app has written its workspace snapshot.
async fn wait_for_snapshot(session: &Session) -> Result<()> {
    let deadline = Instant::now() + SNAPSHOT_WRITTEN_MAX;
    loop {
        let state = session.context.storage_state(None).await?;
        let written = state.origins.iter().any(|origin| {
            origin
                .local_storage
                .iter()
                .any(|item| item.name == SNAPSHOT_STORAGE_KEY)
        });
        if written {
            return Ok(());
        }
        ensure!(
            Instant::now() < deadline,
            "the app wrote no workspace snapshot within {SNAPSHOT_WRITTEN_MAX:?}"
        );
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
}

/// Retries from the open details until the server answers and the status mark leaves.
async fn retry_until_answered(page: &Page, words: &Words) -> Result<()> {
    let retry = page.get_by_role(
        AriaRole::Button,
        Some(GetByRoleOptions::default().name(words.retry).exact(true)),
    );
    if retry.count().await? > 0 {
        retry.click(None).await?;
    }
    expect(status_mark(page))
        .with_timeout(RECOVERED_MAX)
        .to_be_hidden()
        .await
        .context("the status mark leaves once the server answers with current data")?;
    expect(page.locator(".connection-status-details"))
        .with_timeout(DETAILS_CLOSED_MAX)
        .to_be_hidden()
        .await
        .context("the details close themselves after saying the app is connected")?;
    Ok(())
}

fn unix_ms_now() -> Result<u64> {
    Ok(u64::try_from(
        SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis(),
    )?)
}
