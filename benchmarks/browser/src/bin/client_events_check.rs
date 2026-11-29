//! Checks the client event log in a headless browser at phone size against an isolated server: the
//! page reports its start and its stream session to the server; a panic shows the reload notice
//! instead of a frozen page, in English and Brazilian Portuguese; the panic reaches the server once
//! the notice's link reloads the page; and Connections lists what the server kept.
//!
//! `just e2e-client-events` builds the client and server and runs it in Chromium, writing
//! screenshots under `.artifacts/client-events-check/`.

use std::{
    fs,
    path::Path,
    time::{Duration, Instant},
};

use anyhow::{Context as _, Result, bail, ensure};
use mimux_benchmarks::custom_report;
use mimux_browser_benchmarks::{
    app::{self, ServerOptions, ServerProcess},
    browser::{self, Session},
};
use mimux_models::connections::client_event::{
    ClientEventKind, ClientEventTime, StoredClientEvent,
};
use playwright_rs::{
    expect,
    protocol::{AriaRole, GetByRoleOptions, Page},
};

/// Outlasts the page's gathering delay before it sends its events, and the open of its session.
const REPORT_TIMEOUT: Duration = Duration::from_secs(30);
const POLL_INTERVAL: Duration = Duration::from_millis(500);
/// What the debug build's panic for checks says.
const CHECK_PANIC_MESSAGE: &str = "a client event check asked for this panic";
const PANIC_NOTICE: &str = "[data-testid=\"panic-notice\"]";
const CONNECTION_LOG: &str = "[data-testid=\"connection-log\"]";

#[tokio::main]
async fn main() -> Result<()> {
    if let Some(reason) = app::built_app_missing_reason() {
        bail!(reason);
    }
    let artifacts = custom_report::workspace_root()?.join(".artifacts/client-events-check");
    if artifacts.exists() {
        fs::remove_dir_all(&artifacts)?;
    }
    fs::create_dir_all(&artifacts)?;
    let server = app::start(ServerOptions {
        log_path: Some(artifacts.join("server-en.log")),
        ..ServerOptions::default()
    })
    .await?;
    let english = open_session(&server, "en-US").await?;
    let outcome = english_journey(&server, &english.page, &artifacts).await;
    finish(english, outcome, &artifacts.join("failure-en.png")).await?;
    // Each browser pairs with a server of its own, as the app trades its pairing cookie for a
    // device credential.
    let server = app::start(ServerOptions {
        log_path: Some(artifacts.join("server-pt.log")),
        ..ServerOptions::default()
    })
    .await?;
    let portuguese = open_session(&server, "pt-BR").await?;
    let outcome = portuguese_journey(&server, &portuguese.page, &artifacts).await;
    finish(portuguese, outcome, &artifacts.join("failure-pt.png")).await?;
    println!(
        "the client event log reached the server and the panic notice showed; screenshots in {}",
        artifacts.display()
    );
    Ok(())
}

async fn open_session(server: &ServerProcess, locale: &str) -> Result<Session> {
    let session = browser::open_with(|options| options.locale(locale.to_owned())).await?;
    server.authorize(&session.page).await?;
    Ok(session)
}

async fn finish(session: Session, outcome: Result<()>, failure: &Path) -> Result<()> {
    if outcome.is_err() {
        let _ = session.page.screenshot_to_file(failure, None).await;
    }
    let closed = session.close().await;
    outcome?;
    closed
}

/// Waits until the server keeps an event that `wanted` accepts, returning it.
async fn kept_event(
    server: &ServerProcess,
    what: &str,
    wanted: impl Fn(&StoredClientEvent) -> bool,
) -> Result<StoredClientEvent> {
    let client = server.client().await?;
    let deadline = Instant::now() + REPORT_TIMEOUT;
    loop {
        let listing = client
            .list_client_events_since(ClientEventTime::from_unix_millis(0), None)
            .await?;
        if let Some(event) = listing.events.into_iter().find(|event| wanted(event)) {
            return Ok(event);
        }
        ensure!(Instant::now() < deadline, "the server kept no {what}");
        tokio::time::sleep(POLL_INTERVAL).await;
    }
}

/// Panics the page through the debug build's export for checks. The call itself fails, since the
/// panic aborts it, so only the page's response counts.
async fn panic_page(page: &Page) -> Result<()> {
    let _ = page
        .evaluate_expression("window.wasmBindings.mimux_panic_for_check()")
        .await;
    expect(page.locator(PANIC_NOTICE))
        .to_be_visible()
        .await
        .context("the panic shows the reload notice")?;
    Ok(())
}

async fn english_journey(server: &ServerProcess, page: &Page, artifacts: &Path) -> Result<()> {
    page.goto(&server.url("/"), None).await?;
    kept_event(server, "page start", |stored| {
        matches!(stored.event.kind, ClientEventKind::PageStarted(_)) && stored.device.is_some()
    })
    .await?;
    // The first session may open before the box names itself, which reopens the session.
    kept_event(server, "session open naming its box", |stored| {
        matches!(stored.event.kind, ClientEventKind::SessionOpened { .. })
            && stored
                .event
                .gateway
                .as_ref()
                .is_some_and(|gateway| gateway.to_string() == app::MACHINE_NAME)
    })
    .await?;

    panic_page(page).await?;
    expect(page.get_by_text("Mimux stopped working", true))
        .to_be_visible()
        .await?;
    page.screenshot_to_file(&artifacts.join("panic-notice-en.png"), None)
        .await?;
    page.get_by_role(
        AriaRole::Link,
        Some(GetByRoleOptions::default().name("Reload").exact(true)),
    )
    .click(None)
    .await?;
    expect(page.locator(PANIC_NOTICE))
        .to_be_hidden()
        .await
        .context("the reloaded page runs again")?;
    let panic = kept_event(server, "panic", |stored| {
        matches!(&stored.event.kind, ClientEventKind::Panic { message } if message.as_str().contains(CHECK_PANIC_MESSAGE))
    })
    .await
    .context("the reloaded page sends the panic its predecessor recorded")?;
    let ClientEventKind::Panic { message } = &panic.event.kind else {
        bail!("the kept event is no panic");
    };
    ensure!(
        message.as_str().contains("src/main.rs:"),
        "the panic names where it happened: {message:?}"
    );

    page.goto(&server.url("/settings/connections"), None)
        .await?;
    let log = page.locator(CONNECTION_LOG);
    expect(log.clone()).to_be_visible().await?;
    log.get_by_text("Show the last day", true)
        .click(None)
        .await?;
    expect(log.get_by_text("The app stopped:", false))
        .to_be_visible()
        .await
        .context("Connections lists the panic")?;
    expect(log.get_by_text("Connected in", false).first())
        .to_be_visible()
        .await
        .context("Connections lists the session open")?;
    log.scroll_into_view_if_needed().await?;
    page.screenshot_to_file(&artifacts.join("connection-log-en.png"), None)
        .await?;
    Ok(())
}

async fn portuguese_journey(server: &ServerProcess, page: &Page, artifacts: &Path) -> Result<()> {
    page.goto(&server.url("/"), None).await?;
    kept_event(server, "session open", |stored| {
        matches!(stored.event.kind, ClientEventKind::SessionOpened { .. })
    })
    .await?;
    panic_page(page).await?;
    expect(page.get_by_text("O Mimux parou de funcionar", true))
        .to_be_visible()
        .await?;
    expect(page.get_by_role(
        AriaRole::Link,
        Some(GetByRoleOptions::default().name("Recarregar").exact(true)),
    ))
    .to_be_visible()
    .await?;
    page.screenshot_to_file(&artifacts.join("panic-notice-pt.png"), None)
        .await?;
    Ok(())
}
