//! Checks, in headless Chromium at phone size, that the app page works under the content security
//! policy its server sends without the browser refusing anything the page loads: the client starts
//! from its shell's scripts, its WebTransport session carries a stand-in app's waiting item to
//! Home, and the item opens the app's page in its frame.
//!
//! `just e2e-content-security` builds the debug application and runs it, writing a failure's
//! screenshot and the server log under `.artifacts/content-security-check/`.

use std::{fs, path::Path, time::Duration};

use anyhow::{Context as _, Result, bail, ensure};
use mimux_benchmarks::custom_report;
use mimux_browser_benchmarks::{
    app::{self, ServerOptions, ServerProcess},
    browser::{self, Engine, Session},
    console::{self, ConsoleErrors},
    handles,
};
use playwright_rs::{
    expect,
    protocol::{AriaRole, FilterOptions, FrameLocator, GetByRoleOptions, Page},
};
use tokio::{
    io::{AsyncReadExt as _, AsyncWriteExt as _},
    net::{UnixListener, UnixStream},
};

const POLICY_HEADER: &str = "content-security-policy";
/// The directive that refuses inline scripts, which the page's own loader must not need.
const SCRIPT_DIRECTIVE: &str = "script-src 'self' 'wasm-unsafe-eval'";
/// Chromium reports each refusal as a console error naming the policy.
const REFUSAL_MARKER: &str = "Content Security Policy";
const STUB_APP_ID: &str = "stub";
const STUB_ITEM_TITLE: &str = "Stub round";
const STUB_PAGE_HEADING: &str = "Stub app page";
/// Covers the client's start, its stream session, and the app's mount.
const STEP_TIMEOUT: Duration = Duration::from_secs(30);
/// Well inside the server's bound on a silent items feed.
const FEED_KEEPALIVE_INTERVAL: Duration = Duration::from_secs(5);
const REQUEST_HEAD_BYTES_MAX: usize = 16 * 1024;

#[tokio::main]
async fn main() -> Result<()> {
    if let Some(reason) = app::built_app_missing_reason() {
        bail!(reason);
    }
    ensure!(
        Engine::from_env()? == Engine::Chromium,
        "the check needs Chromium: Home's activity rides WebTransport"
    );
    let artifacts = custom_report::workspace_root()?.join(".artifacts/content-security-check");
    if artifacts.exists() {
        fs::remove_dir_all(&artifacts)?;
    }
    fs::create_dir_all(&artifacts)?;

    let stub_directory = tempfile::tempdir().context("creating the stand-in app's directory")?;
    let stub_socket = stub_directory.path().join("web.sock");
    let stub = tokio::spawn(serve_stub_app(
        UnixListener::bind(&stub_socket).context("binding the stand-in app's socket")?,
    ));
    let server = app::start(ServerOptions {
        log_path: Some(artifacts.join("server.log")),
        config: Some(stub_app_config(&stub_socket)?),
        ..ServerOptions::default()
    })
    .await?;
    let session = browser::open().await?;
    let console_errors = console::capture_errors(&session.page).await?;
    let outcome = without_refusals(journey(&server, &session.page).await, &console_errors);
    let finished = finish(session, outcome, &artifacts.join("failure.png")).await;
    stub.abort();
    finished?;

    println!("the app page ran under its content security policy without a refusal");
    Ok(())
}

fn stub_app_config(socket: &Path) -> Result<String> {
    let socket = socket
        .to_str()
        .context("the stand-in app's socket path is not UTF-8")?;
    // A JSON string is a TOML basic string.
    Ok(format!(
        "[[apps]]\nid = \"{STUB_APP_ID}\"\nname = \"Stub\"\nsocket = {}\n",
        serde_json::to_string(socket)?
    ))
}

async fn journey(server: &ServerProcess, page: &Page) -> Result<()> {
    server.authorize(page).await?;
    let shell = page
        .goto(&server.url("/"), None)
        .await?
        .context("the app page sent no response")?;
    let policy = shell.headers().get(POLICY_HEADER).cloned();
    ensure!(
        policy
            .as_deref()
            .is_some_and(|policy| policy.contains(SCRIPT_DIRECTIVE)),
        "the app page's policy does not refuse inline scripts: {policy:?}"
    );
    opens_the_item_from_home(page).await
}

/// Fails with the refusals the browser reported, ahead of the journey's own failure, which they
/// may explain.
fn without_refusals(outcome: Result<()>, console_errors: &ConsoleErrors) -> Result<()> {
    let refusals: Vec<String> = console_errors
        .messages()
        .into_iter()
        .filter(|message| message.contains(REFUSAL_MARKER))
        .collect();
    if refusals.is_empty() {
        return outcome;
    }
    let journey = outcome
        .err()
        .map_or_else(String::new, |error| format!("\nthen: {error:#}"));
    bail!("the browser refused what the page loads: {refusals:#?}{journey}")
}

/// Home lists the stand-in app's item, which only the WebTransport session carries, and the item
/// opens the app's page in its frame.
async fn opens_the_item_from_home(page: &Page) -> Result<()> {
    let item = page
        .locator(".app-item-row")
        .filter(FilterOptions::default().has_text(STUB_ITEM_TITLE));
    expect(item.clone())
        .with_timeout(STEP_TIMEOUT)
        .to_be_visible()
        .await
        .context("Home lists the app's item from the stream session")?;
    item.locator(".list-row").click(None).await?;
    expect(
        app_frame(page).get_by_role(
            AriaRole::Heading,
            Some(
                GetByRoleOptions::default()
                    .name(STUB_PAGE_HEADING)
                    .exact(true),
            ),
        ),
    )
    .with_timeout(STEP_TIMEOUT)
    .to_be_visible()
    .await
    .context("the item opens the app's page in its frame")?;
    Ok(())
}

fn app_frame(page: &Page) -> FrameLocator {
    page.frame_locator(format!("{} iframe", handles::APP_FRAME.selector()).as_str())
}

async fn finish(session: Session, outcome: Result<()>, failure: &Path) -> Result<()> {
    if outcome.is_err() {
        let _ = session.page.screenshot_to_file(failure, None).await;
    }
    let closed = session.close().await;
    outcome?;
    closed
}

/// Answers the stand-in app's socket until the task is aborted: one waiting item on its items
/// feed, nothing for its other `/mimux/` requests, and its page for any other path.
async fn serve_stub_app(listener: UnixListener) -> Result<()> {
    loop {
        let (stream, _) = listener.accept().await?;
        tokio::spawn(async move {
            let _ = answer_stub_request(stream).await;
        });
    }
}

async fn answer_stub_request(mut stream: UnixStream) -> Result<()> {
    let path = read_request_path(&mut stream).await?;
    if path.starts_with(mimux_wire::apps::items_feed::ITEMS_FEED_PATH) {
        return follow_stub_feed(stream).await;
    }
    let (status, content_type, body) = if path.starts_with("/mimux/") {
        ("404 Not Found", "text/plain", "not found".to_owned())
    } else {
        (
            "200 OK",
            "text/html; charset=utf-8",
            format!("<!doctype html><title>Stub</title><h1>{STUB_PAGE_HEADING}</h1>"),
        )
    };
    let response = format!(
        "HTTP/1.1 {status}\r\ncontent-type: {content_type}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(response.as_bytes()).await?;
    Ok(stream.shutdown().await?)
}

/// Sends the feed's one snapshot, then comments, until the server leaves the stream.
async fn follow_stub_feed(mut stream: UnixStream) -> Result<()> {
    let snapshot = serde_json::json!({
        "items": [{
            "id": "round-1",
            "title": STUB_ITEM_TITLE,
            "state": "needs_you",
            "link": "rounds/1",
        }],
    });
    let head =
        "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ncache-control: no-store\r\n\r\n";
    stream
        .write_all(format!("{head}event: items\ndata: {snapshot}\n\n").as_bytes())
        .await?;
    loop {
        tokio::time::sleep(FEED_KEEPALIVE_INTERVAL).await;
        stream.write_all(b": keepalive\n\n").await?;
    }
}

/// Reads a request's head and returns its path, ignoring any body.
async fn read_request_path(stream: &mut UnixStream) -> Result<String> {
    let mut head = Vec::new();
    let mut chunk = [0_u8; 1024];
    while !head.windows(4).any(|window| window == b"\r\n\r\n") {
        ensure!(
            head.len() < REQUEST_HEAD_BYTES_MAX,
            "the request's head is too long"
        );
        let read = stream.read(&mut chunk).await?;
        ensure!(read > 0, "the request ended inside its head");
        head.extend_from_slice(&chunk[..read]);
    }
    let head = String::from_utf8_lossy(&head);
    head.lines()
        .next()
        .and_then(|request_line| request_line.split(' ').nth(1))
        .map(str::to_owned)
        .context("the request names no path")
}
