//! Checks the different-version notice in a headless browser at phone size. The client is built
//! with a recorded build identity, and the check answers the authentication check in the isolated
//! server's place with another wire contract and a chosen build: a newer server offers Update
//! app, which reloads the page; an older one names itself as the computer to update; one without a
//! build says the order is unknown; and once the answer reports the client's own contract, neither
//! a reload nor a new page shows the notice.
//!
//! `just e2e-version-notice` builds the client and server with the identity and runs it in
//! Chromium, writing screenshots under `.artifacts/version-notice-check/`.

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
use mimux_client::request;
use mimux_wire::pb;
use parking_lot::Mutex;
use playwright_rs::{
    expect,
    protocol::{AriaRole, FulfillOptions, GetByRoleOptions, Page, Route},
};
use prost::Message as _;

const AUTHENTICATION_CALL: &str = "**/mimux.v1.ConnectionService/GetConnectionAuthentication";
const OTHER_CONTRACT: &str = "0000000000000000";
const SERVER_COMMIT: &str = "582a071f";
const DAY_SECONDS: i64 = 86_400;
const RELOAD_TIMEOUT: Duration = Duration::from_secs(30);
/// Outlasts the connection status's delay before it shows a first check.
const STATUS_SETTLE: Duration = Duration::from_secs(3);
/// Outlasts the dialog's opening transition, so screenshots show it settled.
const DIALOG_SETTLE: Duration = Duration::from_millis(600);
const GRPC_WEB_MESSAGE_FLAG: u8 = 0;
const GRPC_WEB_TRAILERS_FLAG: u8 = 0x80;
const GRPC_OK_TRAILERS: &[u8] = b"grpc-status:0\r\n";

/// What the rewritten authentication answer reports instead of the server's own facts.
#[derive(Clone, Copy)]
enum ServerAnswer {
    Own,
    OtherContract {
        committed_at_offset_seconds: Option<i64>,
    },
}

#[tokio::main]
async fn main() -> Result<()> {
    if let Some(reason) = app::built_app_missing_reason() {
        bail!(reason);
    }
    let app_committed_at = std::env::var("MIMUX_BUILD_COMMITTED_AT_UNIX_SECONDS")
        .context("the client's build identity is missing; run `just e2e-version-notice`")?
        .parse::<i64>()?;
    let artifacts = custom_report::workspace_root()?.join(".artifacts/version-notice-check");
    if artifacts.exists() {
        fs::remove_dir_all(&artifacts)?;
    }
    fs::create_dir_all(&artifacts)?;
    let server = app::start(ServerOptions {
        log_path: Some(artifacts.join("server.log")),
        ..ServerOptions::default()
    })
    .await?;
    let answer = Arc::new(Mutex::new(ServerAnswer::Own));
    let english = open_session(&server, "en-US", &answer, app_committed_at).await?;
    let outcome = english_journey(&server, &english.page, &answer, &artifacts).await;
    finish(english, outcome, &artifacts.join("failure-en.png")).await?;
    // The app trades its pairing cookie for a device credential, which revokes the cookie's
    // pairing, so the next browser pairs with a server of its own.
    let server = app::start(ServerOptions::default()).await?;
    *answer.lock() = ServerAnswer::Own;
    let portuguese = open_session(&server, "pt-BR", &answer, app_committed_at).await?;
    let outcome = portuguese_journey(&server, &portuguese.page, &answer, &artifacts).await;
    finish(portuguese, outcome, &artifacts.join("failure-pt.png")).await?;
    println!(
        "the version notice named both builds and cleared once they matched; screenshots in {}",
        artifacts.display()
    );
    Ok(())
}

async fn open_session(
    server: &ServerProcess,
    locale: &str,
    answer: &Arc<Mutex<ServerAnswer>>,
    app_committed_at: i64,
) -> Result<Session> {
    let session = browser::open_with(|options| options.locale(locale.to_owned())).await?;
    server.authorize(&session.page).await?;
    let device_id = browser_device_id(server).await?;
    let answer = Arc::clone(answer);
    session
        .context
        .route(AUTHENTICATION_CALL, move |route| {
            let answer = *answer.lock();
            answer_authentication(route, answer, device_id.clone(), app_committed_at)
        })
        .await?;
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

/// Answers the authentication check as the server would for the paired browser, with another
/// contract and the chosen build; route fetches lose the request's binary body, so the check
/// builds the whole answer.
async fn answer_authentication(
    route: Route,
    answer: ServerAnswer,
    device_id: String,
    app_committed_at: i64,
) -> playwright_rs::Result<()> {
    let ServerAnswer::OtherContract {
        committed_at_offset_seconds,
    } = answer
    else {
        return route.continue_(None).await;
    };
    let message = pb::GetConnectionAuthenticationResponse {
        authenticated: true,
        device_id: Some(device_id),
        wire_contract: OTHER_CONTRACT.to_owned(),
        upload_size_bytes_max: None,
        machine_name: Some(app::MACHINE_NAME.to_owned()),
        workspace_peers: Vec::new(),
        server_build: committed_at_offset_seconds.map(|offset| pb::BuildIdentity {
            commit: SERVER_COMMIT.to_owned(),
            committed_at_unix_seconds: app_committed_at + offset,
        }),
    }
    .encode_to_vec();
    let mut body = grpc_web_frame(GRPC_WEB_MESSAGE_FLAG, &message);
    body.extend(grpc_web_frame(GRPC_WEB_TRAILERS_FLAG, GRPC_OK_TRAILERS));
    route
        .fulfill(
            FulfillOptions::builder()
                .status(200)
                .content_type("application/grpc-web+proto")
                .body(body)
                .build(),
        )
        .await
}

fn grpc_web_frame(flag: u8, payload: &[u8]) -> Vec<u8> {
    let length = u32::try_from(payload.len()).unwrap_or(u32::MAX);
    let mut frame = Vec::with_capacity(5 + payload.len());
    frame.push(flag);
    frame.extend_from_slice(&length.to_be_bytes());
    frame.extend_from_slice(payload);
    frame
}

async fn browser_device_id(server: &ServerProcess) -> Result<String> {
    let devices = server
        .client()
        .await?
        .connections()
        .list_paired_devices(request(pb::ListPairedDevicesRequest {}))
        .await?
        .into_inner()
        .devices;
    match devices.as_slice() {
        [device] => Ok(device.device_id.clone()),
        _ => bail!(
            "expected the one paired browser, found {} devices",
            devices.len()
        ),
    }
}

fn status_mark(page: &Page) -> playwright_rs::protocol::Locator {
    page.locator("[data-testid=\"connection-status\"]")
}

async fn open_notice(page: &Page, url: &str) -> Result<()> {
    page.goto(url, None).await?;
    let mark = status_mark(page);
    expect(mark.clone())
        .with_timeout(RELOAD_TIMEOUT)
        .to_have_attribute("data-state", "different-version")
        .await
        .context("the status mark reports a different version")?;
    mark.click(None).await?;
    expect(page.locator("[data-testid=\"connection-versions\"]"))
        .to_be_visible()
        .await?;
    tokio::time::sleep(DIALOG_SETTLE).await;
    Ok(())
}

fn button(page: &Page, name: &str) -> playwright_rs::protocol::Locator {
    page.get_by_role(
        AriaRole::Button,
        Some(GetByRoleOptions::default().name(name).exact(true)),
    )
}

async fn english_journey(
    server: &ServerProcess,
    page: &Page,
    answer: &Mutex<ServerAnswer>,
    artifacts: &Path,
) -> Result<()> {
    *answer.lock() = ServerAnswer::OtherContract {
        committed_at_offset_seconds: Some(DAY_SECONDS),
    };
    open_notice(page, &server.url("/")).await?;
    expect(page.get_by_text("runs a newer version of Mimux than this app", false))
        .to_be_visible()
        .await?;
    expect(page.get_by_text(SERVER_COMMIT, true))
        .to_be_visible()
        .await?;
    page.screenshot_to_file(&artifacts.join("server-newer-en.png"), None)
        .await?;

    let loads = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&loads);
    page.on_load(move || {
        counted.fetch_add(1, Ordering::SeqCst);
        std::future::ready(Ok(()))
    })
    .await?;
    button(page, "Update app").click(None).await?;
    let deadline = Instant::now() + RELOAD_TIMEOUT;
    while loads.load(Ordering::SeqCst) == 0 {
        ensure!(
            Instant::now() < deadline,
            "Update app did not reload the page"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    expect(status_mark(page))
        .with_timeout(RELOAD_TIMEOUT)
        .to_have_attribute("data-state", "different-version")
        .await
        .context("the reloaded page still reports the server's other contract")?;

    *answer.lock() = ServerAnswer::Own;
    page.reload(None).await?;
    tokio::time::sleep(STATUS_SETTLE).await;
    expect(status_mark(page))
        .to_be_hidden()
        .await
        .context("a matching contract shows no notice")?;
    page.screenshot_to_file(&artifacts.join("matching-en.png"), None)
        .await?;
    let reopened = page.context()?.new_page().await?;
    reopened.goto(&server.url("/"), None).await?;
    tokio::time::sleep(STATUS_SETTLE).await;
    expect(status_mark(&reopened))
        .to_be_hidden()
        .await
        .context("a new page on a matching server shows no notice")?;
    reopened.close().await?;
    Ok(())
}

async fn portuguese_journey(
    server: &ServerProcess,
    page: &Page,
    answer: &Mutex<ServerAnswer>,
    artifacts: &Path,
) -> Result<()> {
    *answer.lock() = ServerAnswer::OtherContract {
        committed_at_offset_seconds: Some(-2 * DAY_SECONDS),
    };
    open_notice(page, &server.url("/")).await?;
    expect(page.get_by_text("Este app é mais novo que o Mimux de", false))
        .to_be_visible()
        .await?;
    ensure!(
        button(page, "Atualizar app").count().await? == 0,
        "an older server offers no app update"
    );
    page.screenshot_to_file(&artifacts.join("app-newer-pt.png"), None)
        .await?;

    *answer.lock() = ServerAnswer::OtherContract {
        committed_at_offset_seconds: None,
    };
    open_notice(page, &server.url("/")).await?;
    expect(page.get_by_text("nenhuma das versões indica qual é a mais nova", false))
        .to_be_visible()
        .await?;
    expect(page.get_by_text("Versão desconhecida", true))
        .to_be_visible()
        .await?;
    page.screenshot_to_file(&artifacts.join("unknown-pt.png"), None)
        .await?;
    Ok(())
}
