//! The bundled stand-in app the check fronts unless an adapter names another: a server on a Unix
//! socket in its directory that lists the items the check seeds, filed under their folders, on its
//! items feed and on a root page scoped to the project mimux names, with one page per item that
//! reports where it is. The check's own executable runs it, through the verbs that
//! [`super::fixture::Adapter`] describes plus the two its start command uses: `start` returns
//! once the server answers, starting it when it does not, and `serve` is that server.

use std::{
    collections::BTreeMap,
    ffi::OsString,
    fmt::Write as _,
    fs,
    path::{Path, PathBuf},
    process::Stdio,
    sync::Arc,
    time::Duration,
};

use anyhow::{Context as _, Result, bail, ensure};
use axum::{
    Router,
    extract::{self, State},
    http::{HeaderMap, StatusCode},
    response::{
        Html, IntoResponse as _, Response,
        sse::{Event, KeepAlive, Sse},
    },
    routing::{get, post},
};
use futures_util::StreamExt as _;
use mimux_wire::apps::{PROJECT_PATH_HEADER, items_feed::ITEMS_FEED_PATH};
use serde::{Deserialize, Serialize};
use tokio::{
    io::{AsyncReadExt as _, AsyncWriteExt as _},
    net::{UnixListener, UnixStream},
    sync::Notify,
};

use super::fixture::{ItemSeed, PreparedApp};

/// The first argument that makes the check's executable act as the stand-in.
pub(super) const COMMAND: &str = "stand-in";
const SOCKET_FILE: &str = "web.sock";
const ITEMS_FILE: &str = "items.json";
const SERVE_LOG_FILE: &str = "serve.log";
/// Asks the server to exit, so `stop` needs no process ID.
const STOP_PATH: &str = "/stand-in/stop";
/// Bounds how long `start` and `stop` wait for the server to answer or to go.
const SOCKET_WAIT_MAX: Duration = Duration::from_secs(10);
const SOCKET_POLL_INTERVAL: Duration = Duration::from_millis(50);
/// Bounds a server whose check ended without stopping it.
const SERVE_DURATION_MAX: Duration = Duration::from_mins(30);
const DIRECTORY_POLL_INTERVAL: Duration = Duration::from_secs(1);

/// Runs the verb `arguments` name: `prepare <directory> <items-file>`, `start <directory>`,
/// `serve <directory>` or `stop <directory>`.
pub(super) async fn run(arguments: impl Iterator<Item = OsString>) -> Result<()> {
    let arguments: Vec<OsString> = arguments.collect();
    let verb = arguments.first().and_then(|verb| verb.to_str());
    match (verb, &arguments[..]) {
        (Some("prepare"), [_, directory, items]) => prepare(Path::new(directory), Path::new(items)),
        (Some("start"), [_, directory]) => start(Path::new(directory)).await,
        (Some("serve"), [_, directory]) => serve(Path::new(directory)).await,
        (Some("stop"), [_, directory]) => stop(Path::new(directory)).await,
        _ => bail!(
            "usage: {COMMAND} prepare <directory> <items-file> | start <directory> | serve <directory> | stop <directory>"
        ),
    }
}

/// An item the server lists: a seed with when it started waiting.
#[derive(Clone, Deserialize, Serialize)]
struct StoredItem {
    key: ItemKey,
    title: String,
    folder: PathBuf,
    since: String,
}

impl StoredItem {
    fn link(&self) -> String {
        format!("items/{}/", self.key.0)
    }
}

/// An item's key, which its page's path carries as it is: lowercase ASCII letters, digits and
/// hyphens.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(try_from = "String")]
struct ItemKey(String);

impl TryFrom<String> for ItemKey {
    type Error = anyhow::Error;

    fn try_from(key: String) -> Result<Self> {
        ensure!(
            !key.is_empty()
                && key
                    .bytes()
                    .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-'),
            "the item key {key:?} is not lowercase letters, digits and hyphens"
        );
        Ok(Self(key))
    }
}

/// Fills the app's directory with the seeded items, and prints how mimux reaches it.
fn prepare(directory: &Path, items: &Path) -> Result<()> {
    let directory = std::path::absolute(directory)?;
    let seeds: Vec<ItemSeed> = serde_json::from_slice(
        &fs::read(items).with_context(|| format!("reading {}", items.display()))?,
    )
    .context("reading the items to seed")?;
    let now = jiff::Timestamp::now();
    let mut stored = Vec::with_capacity(seeds.len());
    for (minutes_before, seed) in (1..=i64::try_from(seeds.len())?).rev().zip(seeds) {
        let since = now.checked_sub(jiff::SignedDuration::from_mins(minutes_before))?;
        stored.push(StoredItem {
            key: ItemKey::try_from(seed.key)?,
            title: seed.title,
            folder: seed.folder,
            since: since.to_string(),
        });
    }
    fs::write(directory.join(ITEMS_FILE), serde_json::to_vec(&stored)?)
        .with_context(|| format!("writing the items into {}", directory.display()))?;
    let program = std::env::current_exe()?;
    let start = Vec::from(
        [
            path_text(&program)?,
            COMMAND,
            "start",
            path_text(&directory)?,
        ]
        .map(str::to_owned),
    );
    let prepared = PreparedApp {
        socket: directory.join(SOCKET_FILE),
        start,
        links: stored
            .iter()
            .map(|item| (item.key.0.clone(), item.link()))
            .collect::<BTreeMap<_, _>>(),
    };
    println!("{}", serde_json::to_string(&prepared)?);
    Ok(())
}

/// Starts the server unless it answers already, and returns once it answers.
async fn start(directory: &Path) -> Result<()> {
    let socket = directory.join(SOCKET_FILE);
    if UnixStream::connect(&socket).await.is_ok() {
        return Ok(());
    }
    let log = fs::File::create(directory.join(SERVE_LOG_FILE))?;
    // The server outlives this command, which exits once the server answers.
    std::process::Command::new(std::env::current_exe()?)
        .arg(COMMAND)
        .arg("serve")
        .arg(directory)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(log)
        .spawn()
        .context("starting the stand-in's server")?;
    wait_for_socket(&socket, true).await
}

/// Waits until connecting to `socket` succeeds when `answering`, or fails otherwise.
async fn wait_for_socket(socket: &Path, answering: bool) -> Result<()> {
    let deadline = tokio::time::Instant::now() + SOCKET_WAIT_MAX;
    while UnixStream::connect(socket).await.is_ok() != answering {
        ensure!(
            tokio::time::Instant::now() < deadline,
            "the stand-in's server did not {} within {SOCKET_WAIT_MAX:?}",
            if answering { "answer" } else { "stop" }
        );
        tokio::time::sleep(SOCKET_POLL_INTERVAL).await;
    }
    Ok(())
}

/// Asks a running server to exit and waits until its socket stops answering.
async fn stop(directory: &Path) -> Result<()> {
    let socket = directory.join(SOCKET_FILE);
    let Ok(mut stream) = UnixStream::connect(&socket).await else {
        return Ok(());
    };
    let request = format!(
        "POST {STOP_PATH} HTTP/1.1\r\nhost: localhost\r\ncontent-length: 0\r\nconnection: close\r\n\r\n"
    );
    stream.write_all(request.as_bytes()).await?;
    // The server may exit before it answers; only its socket going quiet matters.
    let _ = tokio::time::timeout(SOCKET_WAIT_MAX, stream.read_to_end(&mut Vec::new())).await;
    wait_for_socket(&socket, false).await
}

#[derive(Clone)]
struct Served {
    items: Arc<Vec<StoredItem>>,
    stop: Arc<Notify>,
}

/// Serves the app until asked to stop, its directory goes, or [`SERVE_DURATION_MAX`] passes.
async fn serve(directory: &Path) -> Result<()> {
    let items: Vec<StoredItem> = serde_json::from_slice(&fs::read(directory.join(ITEMS_FILE))?)?;
    let socket = directory.join(SOCKET_FILE);
    // An earlier server's socket file outlives it.
    if socket.exists() {
        fs::remove_file(&socket)?;
    }
    let listener = UnixListener::bind(&socket).context("binding the stand-in's socket")?;
    let served = Served {
        items: Arc::new(items),
        stop: Arc::new(Notify::new()),
    };
    let stop = Arc::clone(&served.stop);
    let router = Router::new()
        .route("/", get(list_page))
        .route("/items/{key}/", get(item_page))
        .route(ITEMS_FEED_PATH, get(items_feed))
        .route(STOP_PATH, post(stop_request))
        .with_state(served);
    // A feed stays open while mimux follows it, so the server exits rather than draining.
    tokio::select! {
        served = axum::serve(listener, router).into_future() => served.context("serving the stand-in")?,
        () = stop.notified() => {}
        () = directory_removed(directory) => {}
        () = tokio::time::sleep(SERVE_DURATION_MAX) => {}
    }
    Ok(())
}

async fn directory_removed(directory: &Path) {
    while directory.exists() {
        tokio::time::sleep(DIRECTORY_POLL_INTERVAL).await;
    }
}

async fn stop_request(State(served): State<Served>) -> StatusCode {
    served.stop.notify_one();
    StatusCode::NO_CONTENT
}

/// Every item in one snapshot, then keepalives.
async fn items_feed(State(served): State<Served>) -> Response {
    let items = served
        .items
        .iter()
        .map(|item| {
            serde_json::json!({
                "id": item.key.0,
                "title": item.title,
                "state": "needs_you",
                "since": item.since,
                "path": item.folder,
                "link": item.link(),
            })
        })
        .collect::<Vec<_>>();
    let snapshot = serde_json::json!({
        "count_label": { "one": "review", "other": "reviews" },
        "items": items,
    });
    let events = futures_util::stream::once(async move {
        Ok::<_, std::convert::Infallible>(
            Event::default().event("items").data(snapshot.to_string()),
        )
    })
    .chain(futures_util::stream::pending());
    Sse::new(events)
        .keep_alive(KeepAlive::default())
        .into_response()
}

/// The waiting items under the project mimux names, or every one without a project.
async fn list_page(State(served): State<Served>, headers: HeaderMap) -> Response {
    let project = match headers.get(PROJECT_PATH_HEADER) {
        None => None,
        Some(value) => {
            let Some(project) = value.to_str().ok().and_then(percent_decode) else {
                return StatusCode::BAD_REQUEST.into_response();
            };
            Some(PathBuf::from(project))
        }
    };
    let mut rows = String::new();
    for item in served.items.iter().filter(|item| {
        project
            .as_ref()
            .is_none_or(|project| item.folder.starts_with(project))
    }) {
        let _ = write!(
            rows,
            r#"<li><a href="{}">{}</a></li>"#,
            item.link(),
            escape_html(&item.title)
        );
    }
    page(
        "Waiting",
        &format!(
            r#"<ul id="waiting">{rows}</ul><button onclick="parent.postMessage({{mimux:'computers'}}, '*')">Computers</button>"#
        ),
        "",
    )
}

async fn item_page(
    State(served): State<Served>,
    extract::Path(key): extract::Path<String>,
) -> Response {
    let Some(item) = served.items.iter().find(|item| item.key.0 == key) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    page(
        &item.title,
        r#"<p><a href="../../">All waiting</a></p>"#,
        &item.link(),
    )
}

/// A page under `heading` that reports `link` to the frame that shows it.
fn page(heading: &str, body: &str, link: &str) -> Response {
    let report = serde_json::json!({ "mimux": "location", "link": link })
        .to_string()
        .replace('<', "\\u003c");
    let heading = escape_html(heading);
    Html(format!(
        r#"<!doctype html><html lang="en"><meta charset="utf-8"><meta name="viewport" content="width=device-width"><title>{heading}</title><h1>{heading}</h1>{body}<script>if (window.parent !== window) window.parent.postMessage({report}, "*");</script></html>"#
    ))
    .into_response()
}

fn escape_html(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// Decodes percent-encoded UTF-8, such as the project path header or a query value.
pub(super) fn percent_decode(value: &str) -> Option<String> {
    let mut bytes = Vec::with_capacity(value.len());
    let mut rest = value.bytes();
    while let Some(byte) = rest.next() {
        if byte == b'%' {
            let high = char::from(rest.next()?).to_digit(16)?;
            let low = char::from(rest.next()?).to_digit(16)?;
            bytes.push(u8::try_from(high * 16 + low).ok()?);
        } else {
            bytes.push(byte);
        }
    }
    String::from_utf8(bytes).ok()
}

fn path_text(path: &Path) -> Result<&str> {
    path.to_str()
        .with_context(|| format!("{} is not UTF-8", path.display()))
}
