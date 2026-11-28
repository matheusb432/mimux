//! Checks, in headless Chromium at phone size, that the installed app launches when its service
//! worker cannot start the copy of the app it keeps: after the browser evicted that copy, a launch
//! waits for a server slower than the worker's wait for it; and while the server is unreachable,
//! after an update whose build files never arrived, a launch starts the previous copy.
//!
//! Each journey has its own isolated server and browser, since the app trades its pairing cookie
//! for a device credential. The check delays, rewrites, and refuses the service worker's requests
//! to the server through Playwright's service worker routing in Chromium, which
//! `PW_EXPERIMENTAL_SERVICE_WORKER_NETWORK_EVENTS` enables, and evicts the worker's copy through
//! Chromium's storage protocol.
//!
//! `just e2e-app-launch` builds the client and server and runs it in Chromium, writing a failed
//! journey's screenshot and each server's log under `.artifacts/app-launch-check/`.

use std::{
    fs,
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

use anyhow::{Context as _, Result, bail, ensure};
use mimux_benchmarks::custom_report;
use mimux_browser_benchmarks::{
    app::{self, ServerOptions, ServerProcess},
    browser::{self, Session},
};
use mimux_ui_contracts::test_ids;
use playwright_rs::{
    expect,
    protocol::{FulfillOptions, Locator, Page, Route},
};

const STEP_TIMEOUT: Duration = Duration::from_secs(30);
/// Well past the service worker's wait for the server's shell while it keeps one to start instead.
const SLOW_SHELL_DELAY: Duration = Duration::from_secs(3);
/// The hash under which a deploy of another build names its client's script and wasm files.
const DEPLOY_BUILD_HASH: &str = "ffffffffffffffff";
/// How the shell names the client's script and wasm files, each followed by its content's hash.
const CLIENT_FILE_PREFIX: &str = "/mimux-browser-";
const SHELL_MARKER_SELECTOR: &str = r#"meta[name="mimux-app-launch-check"]"#;
const SLOW_SERVER_MARKER: &str = "slow-server";
const DEPLOY_MARKER: &str = "deploy";

#[tokio::main]
async fn main() -> Result<()> {
    if let Some(reason) = app::built_app_missing_reason() {
        bail!(reason);
    }
    ensure!(
        std::env::var_os("PW_EXPERIMENTAL_SERVICE_WORKER_NETWORK_EVENTS").is_some(),
        "the check answers the service worker's requests; run `just e2e-app-launch`"
    );
    let artifacts = custom_report::workspace_root()?.join(".artifacts/app-launch-check");
    if artifacts.exists() {
        fs::remove_dir_all(&artifacts)?;
    }
    fs::create_dir_all(&artifacts)?;

    let evicted_copy = {
        let server = start_server(&artifacts, "evicted-copy").await?;
        let session = browser::open().await?;
        let outcome = launch_after_the_copy_was_evicted(&server, &session).await;
        finish(
            session,
            outcome,
            &artifacts.join("evicted-copy-failure.png"),
        )
        .await
    };
    let interrupted_update = {
        let server = start_server(&artifacts, "interrupted-update").await?;
        let session = browser::open().await?;
        let outcome = launch_offline_after_an_interrupted_update(&server, &session).await;
        finish(
            session,
            outcome,
            &artifacts.join("interrupted-update-failure.png"),
        )
        .await
    };
    let failures: Vec<String> = [evicted_copy, interrupted_update]
        .into_iter()
        .filter_map(Result::err)
        .map(|error| format!("{error:#}"))
        .collect();
    ensure!(failures.is_empty(), "{}", failures.join("\n"));

    println!(
        "the app waited for a slow server without a kept copy, and started its previous copy \
         offline after an interrupted update"
    );
    Ok(())
}

async fn start_server(artifacts: &Path, journey: &str) -> Result<ServerProcess> {
    app::start(ServerOptions {
        log_path: Some(artifacts.join(format!("{journey}-server.log"))),
        ..ServerOptions::default()
    })
    .await
}

async fn finish(session: Session, outcome: Result<()>, failure: &Path) -> Result<()> {
    if outcome.is_err() {
        let _ = session.page.screenshot_to_file(failure, None).await;
    }
    let closed = session.close().await;
    outcome?;
    closed
}

/// The browser evicts the copy the service worker keeps, and the server then takes longer to send
/// the app than the worker waits for it while it keeps one.
async fn launch_after_the_copy_was_evicted(
    server: &ServerProcess,
    session: &Session,
) -> Result<()> {
    install_app(server, session).await?;
    let page = &session.page;
    let shell = with_marker(&server_shell(server, session).await?, SLOW_SERVER_MARKER);
    session
        .context
        .new_cdp_session(page)
        .await?
        .send(
            "Storage.clearDataForOrigin",
            Some(serde_json::json!({
                "origin": server.origin(),
                "storageTypes": "cache_storage",
            })),
        )
        .await
        .context("evicting the service worker's copy of the app")?;
    session
        .context
        .route(&server.url("/"), move |route| {
            let shell = shell.clone();
            async move {
                tokio::time::sleep(SLOW_SHELL_DELAY).await;
                answer_shell(route, shell).await
            }
        })
        .await?;

    page.reload(None)
        .await
        .context("the launch without a kept copy waits for the slow server")?;
    expect(page.locator(SHELL_MARKER_SELECTOR))
        .with_timeout(STEP_TIMEOUT)
        .to_have_attribute("content", SLOW_SERVER_MARKER)
        .await
        .context("the launch starts the shell the slow server sent")?;
    expect(app_bar(page))
        .with_timeout(STEP_TIMEOUT)
        .to_be_visible()
        .await
        .context("the app starts from the slow server's shell")?;
    Ok(())
}

/// The server deploys a build whose files never arrive, then stops answering.
async fn launch_offline_after_an_interrupted_update(
    server: &ServerProcess,
    session: &Session,
) -> Result<()> {
    install_app(server, session).await?;
    let page = &session.page;
    let deployed = deployed_shell(&server_shell(server, session).await?)?;
    session
        .context
        .route(&server.url("/"), move |route| {
            answer_shell(route, deployed.clone())
        })
        .await?;
    let refused_build_files = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&refused_build_files);
    session
        .context
        .route(
            &server.url(&format!("/*{DEPLOY_BUILD_HASH}*")),
            move |route| {
                counted.fetch_add(1, Ordering::SeqCst);
                async move { route.abort(Some("connectionreset")).await }
            },
        )
        .await?;
    page.reload(None).await?;
    let deadline = Instant::now() + STEP_TIMEOUT;
    while refused_build_files.load(Ordering::SeqCst) == 0 {
        ensure!(
            Instant::now() < deadline,
            "the deploy's shell asked for no build files"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }

    session
        .context
        .route(&server.url("/**"), |route| async move {
            route.abort(Some("internetdisconnected")).await
        })
        .await?;
    page.reload(None)
        .await
        .context("the launch while the server is unreachable starts a kept copy")?;
    expect(page.locator(SHELL_MARKER_SELECTOR))
        .to_have_count(0)
        .await
        .context("the interrupted update leaves the previous copy in place")?;
    expect(app_bar(page))
        .with_timeout(STEP_TIMEOUT)
        .to_be_visible()
        .await
        .context("the previous copy of the app starts while the server is unreachable")?;
    Ok(())
}

/// Opens the app and waits for its service worker to activate, which it does once its install
/// has cached the shell and the files that shell loads.
async fn install_app(server: &ServerProcess, session: &Session) -> Result<()> {
    server.authorize(&session.page).await?;
    session.page.goto(&server.url("/"), None).await?;
    // playwright-rs has no binding for a service worker's state, so the page reports its own.
    let active = tokio::time::timeout(
        STEP_TIMEOUT,
        session
            .page
            .evaluate::<(), bool>("navigator.serviceWorker.ready.then(() => true)", None),
    )
    .await
    .context("the app's service worker did not activate in time")??;
    ensure!(active, "the app's service worker did not activate");
    Ok(())
}

async fn server_shell(server: &ServerProcess, session: &Session) -> Result<String> {
    let response = session
        .context
        .request()
        .await?
        .get(&server.url("/index.html"), None)
        .await?;
    ensure!(response.ok(), "the server did not send its shell");
    Ok(response.text().await?)
}

fn with_marker(shell: &str, marker: &str) -> String {
    shell.replacen(
        "<head>",
        &format!(r#"<head><meta name="mimux-app-launch-check" content="{marker}">"#),
        1,
    )
}

/// The shell as a deploy of another build sends it, naming its client's script and wasm files
/// under another hash.
fn deployed_shell(shell: &str) -> Result<String> {
    let mut client_files: Vec<&str> = shell
        .match_indices(CLIENT_FILE_PREFIX)
        .map(|(start, prefix)| {
            let hash_start = start + prefix.len();
            let hash_length = shell[hash_start..]
                .find(|character: char| !character.is_ascii_hexdigit())
                .unwrap_or(shell.len() - hash_start);
            &shell[start..hash_start + hash_length]
        })
        .filter(|client_file| client_file.len() > CLIENT_FILE_PREFIX.len())
        .collect();
    client_files.sort_unstable();
    client_files.dedup();
    ensure!(
        !client_files.is_empty(),
        "the server's shell names no content-hashed client file"
    );
    let renamed = client_files
        .iter()
        .fold(shell.to_owned(), |renamed, client_file| {
            renamed.replace(
                client_file,
                &format!("{CLIENT_FILE_PREFIX}{DEPLOY_BUILD_HASH}"),
            )
        });
    Ok(with_marker(&renamed, DEPLOY_MARKER))
}

async fn answer_shell(route: Route, shell: String) -> playwright_rs::Result<()> {
    route
        .fulfill(
            FulfillOptions::builder()
                .status(200)
                .content_type("text/html; charset=utf-8")
                .body(shell.into_bytes())
                .build(),
        )
        .await
}

/// The app bar every screen shows once the client has started.
fn app_bar(page: &Page) -> Locator {
    page.get_by_test_id(test_ids::APP_BAR.value())
}
