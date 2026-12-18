//! Checks, in a headless browser, that Update app installs the client of another box in use under
//! the app's own address and keeps it, with the content security policy that box sent it with,
//! once the box that served the app answers with an older one.
//!
//! The isolated server serves the app and is the box that served it. The second box exists only
//! in the browser: the check answers its authentication checks with another wire contract and a
//! newer build, and serves its client as the isolated server's, under a newer build and with a
//! marker in its shell. The isolated server's client is built with a recorded build identity, so
//! its own shell names the older build. Answering the service worker's requests needs Playwright's
//! service worker routing in Chromium, which `PW_EXPERIMENTAL_SERVICE_WORKER_NETWORK_EVENTS`
//! enables.
//!
//! `just e2e-app-update` builds the client and server with the identity and runs it in Chromium,
//! writing a failure screenshot under `.artifacts/app-update-check/`.

use std::{
    collections::HashMap,
    fs,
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
    authentication_answer::{grpc_web_body, paired_browser_device_id},
    browser,
};
use mimux_wire::pb;
use playwright_rs::{
    expect,
    protocol::{AriaRole, FetchOptions, FulfillOptions, GetByRoleOptions, Page, Response, Route},
};

const SECOND_BOX_ORIGIN: &str = "https://second-box.test";
const SECOND_BOX_MACHINE: &str = "second-box";
const SECOND_BOX_VERSION: &str = "100.0.0";
const SECOND_BOX_COMMIT: &str = "4567cdef";
const AUTHENTICATION_PATH: &str = "/mimux.v1.ConnectionService/GetConnectionAuthentication";
const OTHER_CONTRACT: &str = "0000000000000000";
const DAY_SECONDS: i64 = 86_400;
const SHELL_MARKER: &str = r#"<meta name="mimux-app-update-check" content="second-box">"#;
const SHELL_MARKER_SELECTOR: &str = r#"meta[name="mimux-app-update-check"]"#;
const STEP_TIMEOUT: Duration = Duration::from_secs(30);
/// Outlasts the service worker's install, which caches the shell and its build assets from the
/// loopback server, and its activation, which claims the page.
const SERVICE_WORKER_SETTLE: Duration = Duration::from_secs(3);

/// The second box serves a higher release whose commit predates this build by a day.
#[derive(Clone, Copy)]
struct AppBuild {
    commit: &'static str,
    committed_at_unix_seconds: i64,
}

#[tokio::main]
async fn main() -> Result<()> {
    if let Some(reason) = app::built_app_missing_reason() {
        bail!(reason);
    }
    ensure!(
        std::env::var_os("PW_EXPERIMENTAL_SERVICE_WORKER_NETWORK_EVENTS").is_some(),
        "the check answers the service worker's requests; run `just e2e-app-update`"
    );
    let app_build = AppBuild {
        commit: std::env::var("MIMUX_BUILD_COMMIT")
            .context("the client's build identity is missing; run `just e2e-app-update`")?
            .leak(),
        committed_at_unix_seconds: std::env::var("MIMUX_BUILD_COMMITTED_AT_UNIX_SECONDS")
            .context("the client's build identity is missing; run `just e2e-app-update`")?
            .parse()?,
    };
    let artifacts = custom_report::workspace_root()?.join(".artifacts/app-update-check");
    if artifacts.exists() {
        fs::remove_dir_all(&artifacts)?;
    }
    fs::create_dir_all(&artifacts)?;
    let server = app::start(ServerOptions {
        log_path: Some(artifacts.join("server.log")),
        ..ServerOptions::default()
    })
    .await?;
    let session = browser::open().await?;
    server.authorize(&session.page).await?;
    let device_id = paired_browser_device_id(&server).await?;
    let serving_box = server.origin();
    let answer_serving_box = device_id.clone();
    session
        .context
        .route(
            &format!("{serving_box}{AUTHENTICATION_PATH}"),
            move |route| {
                answer_authentication(route, serving_box_answer(&answer_serving_box, app_build))
            },
        )
        .await?;
    let asset_source = server.origin();
    session
        .context
        .route(&format!("{SECOND_BOX_ORIGIN}/**"), move |route| {
            let device_id = device_id.clone();
            let asset_source = asset_source.clone();
            async move { answer_second_box(route, &device_id, &asset_source, app_build).await }
        })
        .await?;
    let outcome = journey(&server, &session).await;
    if outcome.is_err() {
        let _ = session
            .page
            .screenshot_to_file(&artifacts.join("failure.png"), None)
            .await;
    }
    let closed = session.close().await;
    outcome?;
    closed?;
    println!(
        "Update app installed the second box's client and kept it over the serving box's older one"
    );
    Ok(())
}

async fn journey(server: &ServerProcess, session: &browser::Session) -> Result<()> {
    let page = &session.page;
    let served_policy = shell_policy(page.goto(&server.url("/"), None).await?)
        .await?
        .context("the server sends the shell with a content security policy")?;
    let deadline = Instant::now() + STEP_TIMEOUT;
    while session.context.service_workers().is_empty() {
        ensure!(
            Instant::now() < deadline,
            "the app registered no service worker"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    tokio::time::sleep(SERVICE_WORKER_SETTLE).await;
    page.reload(None).await?;

    page.goto(&server.url("/settings/connections"), None)
        .await?;
    let use_second_box = page.locator(format!(
        r#"[data-computer^="{SECOND_BOX_ORIGIN}"] [data-testid="use-workspace-box"]"#
    ));
    expect(use_second_box.clone())
        .with_timeout(STEP_TIMEOUT)
        .to_be_visible()
        .await
        .context("Connections offers the second box once it answers and recognizes the app")?;
    use_second_box.click(None).await?;

    page.goto(&server.url("/"), None).await?;
    let mark = page.locator(r#"[data-testid="connection-status"]"#);
    expect(mark.clone())
        .with_timeout(STEP_TIMEOUT)
        .to_have_attribute("data-state", "different-version")
        .await
        .context("the second box, in use, reports a newer version")?;
    mark.click(None).await?;
    let loads = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&loads);
    page.on_load(move || {
        counted.fetch_add(1, Ordering::SeqCst);
        std::future::ready(Ok(()))
    })
    .await?;
    update_app_button(page).click(None).await?;
    let deadline = Instant::now() + STEP_TIMEOUT;
    while loads.load(Ordering::SeqCst) == 0 {
        ensure!(
            Instant::now() < deadline,
            "Update app did not reload the page"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    ensure!(
        page.url().starts_with(&server.origin()),
        "the app stays at the serving box's address"
    );
    expect(page.locator(SHELL_MARKER_SELECTOR))
        .with_timeout(STEP_TIMEOUT)
        .to_have_attribute("content", SECOND_BOX_MACHINE)
        .await
        .context(
            "the reloaded app starts the second box's client over the serving box's older one",
        )?;

    let relaunch = page.reload(None).await?;
    expect(page.locator(SHELL_MARKER_SELECTOR))
        .with_timeout(STEP_TIMEOUT)
        .to_have_attribute("content", SECOND_BOX_MACHINE)
        .await
        .context("a later launch keeps the second box's client")?;
    let relaunch_policy = shell_policy(relaunch).await?;
    ensure!(
        relaunch_policy.as_ref() == Some(&served_policy),
        "a later launch starts the second box's client under the policy that box sent it with, \
         not {relaunch_policy:?}"
    );
    Ok(())
}

async fn shell_policy(navigation: Option<Response>) -> Result<Option<String>> {
    let navigation = navigation.context("the app's navigation has a response")?;
    Ok(navigation.header_value("content-security-policy").await?)
}

fn update_app_button(page: &Page) -> playwright_rs::protocol::Locator {
    page.get_by_role(
        AriaRole::Button,
        Some(GetByRoleOptions::default().name("Update app").exact(true)),
    )
}

/// The serving box recognizes the app, runs the app's own build, and lists the second box.
fn serving_box_answer(
    device_id: &str,
    app_build: AppBuild,
) -> pb::GetConnectionAuthenticationResponse {
    pb::GetConnectionAuthenticationResponse {
        authenticated: true,
        device_id: Some(device_id.to_owned()),
        wire_contract: mimux_wire::WIRE_CONTRACT.to_owned(),
        upload_size_bytes_max: None,
        machine_name: Some(app::MACHINE_NAME.to_owned()),
        workspace_peers: vec![pb::WorkspaceGateway {
            machine_name: SECOND_BOX_MACHINE.to_owned(),
            origin: Some(SECOND_BOX_ORIGIN.to_owned()),
            ..pb::WorkspaceGateway::default()
        }],
        server_build: Some(pb::BuildIdentity {
            version: Some(env!("CARGO_PKG_VERSION").to_owned()),
            commit: app_build.commit.to_owned(),
            committed_at_unix_seconds: app_build.committed_at_unix_seconds,
        }),
        sleep_holds: None,
        wake_relay: None,
        wake_relay_certificates: Vec::new(),
        device_lock: pb::DeviceLock::NotRequired.into(),
        wake_relay_listen: None,
        passcode_cleared_at_unix_seconds: None,
    }
}

/// The second box recognizes the app and runs a newer build on another wire contract.
fn second_box_answer(
    device_id: &str,
    app_build: AppBuild,
) -> pb::GetConnectionAuthenticationResponse {
    pb::GetConnectionAuthenticationResponse {
        authenticated: true,
        device_id: Some(device_id.to_owned()),
        wire_contract: OTHER_CONTRACT.to_owned(),
        upload_size_bytes_max: None,
        machine_name: Some(SECOND_BOX_MACHINE.to_owned()),
        workspace_peers: Vec::new(),
        server_build: Some(second_box_build(app_build)),
        sleep_holds: None,
        wake_relay: None,
        wake_relay_certificates: Vec::new(),
        device_lock: pb::DeviceLock::NotRequired.into(),
        wake_relay_listen: None,
        passcode_cleared_at_unix_seconds: None,
    }
}

fn second_box_build(app_build: AppBuild) -> pb::BuildIdentity {
    pb::BuildIdentity {
        version: Some(SECOND_BOX_VERSION.to_owned()),
        commit: SECOND_BOX_COMMIT.to_owned(),
        committed_at_unix_seconds: app_build.committed_at_unix_seconds - DAY_SECONDS,
    }
}

fn cross_origin_headers(page_origin: &str) -> HashMap<String, String> {
    HashMap::from([
        (
            "access-control-allow-origin".to_owned(),
            page_origin.to_owned(),
        ),
        (
            "access-control-allow-credentials".to_owned(),
            "true".to_owned(),
        ),
        (
            "access-control-expose-headers".to_owned(),
            "grpc-status, grpc-message, x-mimux-build-commit, x-mimux-build-committed-at, \
             x-mimux-build-version, content-security-policy"
                .to_owned(),
        ),
    ])
}

async fn answer_authentication(
    route: Route,
    answer: pb::GetConnectionAuthenticationResponse,
) -> playwright_rs::Result<()> {
    route
        .fulfill(
            FulfillOptions::builder()
                .status(200)
                .content_type("application/grpc-web+proto")
                .body(grpc_web_body(&answer))
                .build(),
        )
        .await
}

/// Answers the second box's authentication checks, refuses its other calls, and serves its client
/// as the isolated server's, under the second box's build.
async fn answer_second_box(
    route: Route,
    device_id: &str,
    asset_source: &str,
    app_build: AppBuild,
) -> playwright_rs::Result<()> {
    let request = route.request();
    let path = request
        .url()
        .strip_prefix(SECOND_BOX_ORIGIN)
        .unwrap_or("/")
        .to_owned();
    let page_origin = request
        .headers()
        .get("origin")
        .cloned()
        .unwrap_or_else(|| asset_source.to_owned());
    let mut headers = cross_origin_headers(&page_origin);
    if path == AUTHENTICATION_PATH {
        headers.insert(
            "content-type".to_owned(),
            "application/grpc-web+proto".to_owned(),
        );
        return route
            .fulfill(
                FulfillOptions::builder()
                    .status(200)
                    .headers(headers)
                    .body(grpc_web_body(&second_box_answer(device_id, app_build)))
                    .build(),
            )
            .await;
    }
    if request.method() != "GET" {
        return route
            .fulfill(
                FulfillOptions::builder()
                    .status(503)
                    .headers(headers)
                    .build(),
            )
            .await;
    }
    let asset = route
        .fetch(
            FetchOptions::builder()
                .url(format!("{asset_source}{path}"))
                .headers(HashMap::from([(
                    "accept-encoding".to_owned(),
                    "identity".to_owned(),
                )]))
                .build(),
        )
        .await?;
    for kept in ["content-type", "content-security-policy"] {
        if let Some((_, value)) = asset
            .headers()
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case(kept))
        {
            headers.insert(kept.to_owned(), value.clone());
        }
    }
    let mut body = asset.body().to_vec();
    if path == "/index.html" || path == "/" {
        let build = second_box_build(app_build);
        if let Some(version) = build.version {
            headers.insert("x-mimux-build-version".to_owned(), version);
        }
        headers.insert("x-mimux-build-commit".to_owned(), build.commit);
        headers.insert(
            "x-mimux-build-committed-at".to_owned(),
            build.committed_at_unix_seconds.to_string(),
        );
        body = String::from_utf8_lossy(&body)
            .replacen("<head>", &format!("<head>{SHELL_MARKER}"), 1)
            .into_bytes();
    }
    route
        .fulfill(
            FulfillOptions::builder()
                .status(asset.status())
                .headers(headers)
                .body(body)
                .build(),
        )
        .await
}
