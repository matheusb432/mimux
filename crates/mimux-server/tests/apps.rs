#![cfg(unix)]
#![allow(clippy::unwrap_used, reason = "unwrap can be used in test setup")]

//! Fronts local apps, stub HTTP servers on temporary Unix sockets, through a real server.

use std::{
    path::{Path, PathBuf},
    process::Stdio,
    sync::{Arc, Mutex},
};

use axum::{
    body::Body,
    extract::{Request, State},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse as _, Response},
};
use futures_util::StreamExt as _;
use mimux_wire::pb::{
    self, ErrorDetail, ErrorReason, IssuePairingCredentialRequest, PairDeviceRequest,
    app_service_client::AppServiceClient, connection_service_client::ConnectionServiceClient,
};
use prost::Message as _;

use crate::support;

mod item_pushes;
mod items;
mod listing;
mod proxy;
mod reveals;

const MEDIA_SIZE: usize = 4096;

struct ConfiguredApp<'a> {
    id: &'a str,
    socket: &'a Path,
    start: &'a [&'a str],
}

fn write_config(workspace: &Path, apps: &[ConfiguredApp<'_>]) -> PathBuf {
    let config = workspace.join("config.toml");
    let entries = apps
        .iter()
        .map(|app| {
            let arguments = app
                .start
                .iter()
                .map(|argument| format!("\"{argument}\""))
                .collect::<Vec<_>>()
                .join(", ");
            let start = if arguments.is_empty() {
                String::new()
            } else {
                format!("start = [{arguments}]\n")
            };
            format!(
                "[[apps]]\nid = \"{}\"\nname = \"App {}\"\nsocket = \"{}\"\n{start}\n",
                app.id,
                app.id,
                app.socket.display()
            )
        })
        .collect::<Vec<_>>()
        .concat();
    std::fs::write(&config, support::named_config(&entries)).unwrap();
    config
}

fn spawn(workspace: &Path, config: &Path) -> support::ServerProcess {
    support::migrate_data_home(&workspace.join(".run/dev-state/data"));
    support::spawn_on_free_port(|port| {
        support::server_command(workspace, &[])
            .args(["--hermetic", "--port", &port.to_string()])
            .env("MIMUX_CONFIG", config)
            .stdout(Stdio::piped())
            .spawn()
            .unwrap()
    })
}

/// A request the stub app received.
#[derive(Clone, Debug)]
struct Received {
    method: String,
    target: String,
    headers: HeaderMap,
    body: Vec<u8>,
}

#[derive(Clone, Default)]
struct Requests(Arc<Mutex<Vec<Received>>>);

impl Requests {
    fn all(&self) -> Vec<Received> {
        self.0.lock().unwrap().clone()
    }

    fn last(&self) -> Received {
        self.all().pop().unwrap()
    }
}

/// An app that records what it receives: `/events` streams one event and stays open,
/// `/media` answers ranges of [`MEDIA_SIZE`] bytes, `/echo` returns the body it got,
/// `/absolute` redirects to another site, and every other path answers a page with headers
/// mimux must drop; the items monitor's own requests get `404` and go unrecorded.
struct StubApp {
    requests: Requests,
    task: tokio::task::JoinHandle<()>,
}

impl StubApp {
    fn serve(socket: &Path) -> Self {
        let listener = tokio::net::UnixListener::bind(socket).unwrap();
        let requests = Requests::default();
        let router = axum::Router::new()
            .fallback(stub_app)
            .with_state(requests.clone());
        let task = tokio::spawn(async move {
            axum::serve(listener, router).await.unwrap();
        });
        Self { requests, task }
    }
}

impl Drop for StubApp {
    fn drop(&mut self) {
        self.task.abort();
    }
}

fn media() -> Vec<u8> {
    (0..MEDIA_SIZE)
        .map(|index| u8::try_from(index % 251).unwrap())
        .collect()
}

/// Whether the server's items monitor sent `parts` rather than a frame: it reads the items feed
/// and icon without the `Accept-Language` that frame requests to those paths here carry.
fn from_items_monitor(parts: &axum::http::request::Parts) -> bool {
    [
        mimux_wire::apps::items_feed::ITEMS_FEED_PATH,
        mimux_wire::apps::items_feed::ICON_PATH,
    ]
    .contains(&parts.uri.path())
        && !parts.headers.contains_key(header::ACCEPT_LANGUAGE)
}

async fn stub_app(State(requests): State<Requests>, request: Request) -> Response {
    let (parts, body) = request.into_parts();
    if from_items_monitor(&parts) {
        return StatusCode::NOT_FOUND.into_response();
    }
    let body = axum::body::to_bytes(body, 4 * 1024 * 1024)
        .await
        .unwrap_or_default();
    requests.0.lock().unwrap().push(Received {
        method: parts.method.to_string(),
        target: parts.uri.to_string(),
        headers: parts.headers.clone(),
        body: body.to_vec(),
    });
    match parts.uri.path() {
        "/events" => {
            let events =
                futures_util::stream::once(async { Ok::<_, !>("event: tick\ndata: 1\n\n") })
                    .chain(futures_util::stream::pending());
            (
                [(header::CONTENT_TYPE, "text/event-stream")],
                Body::from_stream(events),
            )
                .into_response()
        }
        "/media" => {
            let range = parts
                .headers
                .get(header::RANGE)
                .and_then(|range| range.to_str().ok()?.strip_prefix("bytes="))
                .and_then(|range| range.split_once('-'))
                .and_then(|(start, end)| Some((start.parse().ok()?, end.parse().ok()?)));
            let media = media();
            match range {
                Some((start, end)) => (
                    StatusCode::PARTIAL_CONTENT,
                    [
                        (
                            header::CONTENT_RANGE,
                            format!("bytes {start}-{end}/{MEDIA_SIZE}"),
                        ),
                        (header::ACCEPT_RANGES, "bytes".to_owned()),
                    ],
                    media[start..=end].to_vec(),
                )
                    .into_response(),
                None => media.into_response(),
            }
        }
        "/echo" => (
            [(
                header::CONTENT_TYPE,
                parts
                    .headers
                    .get(header::CONTENT_TYPE)
                    .cloned()
                    .unwrap_or(header::HeaderValue::from_static("application/octet-stream")),
            )],
            body,
        )
            .into_response(),
        "/absolute" => (
            StatusCode::FOUND,
            [(header::LOCATION, "https://evil.example/")],
        )
            .into_response(),
        _ => (
            [
                (header::CONTENT_TYPE, "text/html"),
                (header::SET_COOKIE, "app=1"),
                (header::ACCESS_CONTROL_ALLOW_ORIGIN, "*"),
                (header::ACCESS_CONTROL_ALLOW_CREDENTIALS, "true"),
                (header::CONTENT_SECURITY_POLICY, "default-src 'self'"),
                (header::SERVER, "stub"),
                (header::STRICT_TRANSPORT_SECURITY, "max-age=60"),
            ],
            "<h1>Stub</h1>",
        )
            .into_response(),
    }
}

/// Pairs a browser at `origin` and returns its cookie and device ID.
async fn pair(port: u16, origin: &str) -> (String, String) {
    pair_from_page(port, origin, origin).await
}

/// Pairs a browser at `server` from a page at `page`, which another computer may have served,
/// and returns its cookie and device ID.
async fn pair_from_page(port: u16, server: &str, page: &str) -> (String, String) {
    let mut host = ConnectionServiceClient::new(support::connect(port).await);
    let grant = host
        .issue_pairing_credential(IssuePairingCredentialRequest {
            origin: server.to_owned(),
            passcode: None,
        })
        .await
        .unwrap()
        .into_inner();
    let mut exchange = tonic::Request::new(PairDeviceRequest {
        credential: grant.credential,
        label: "App phone".to_owned(),
        credential_in_response: false,
    });
    exchange
        .metadata_mut()
        .insert("origin", page.parse().unwrap());
    let paired = host.pair_device(exchange).await.unwrap();
    let cookie = paired
        .metadata()
        .get("set-cookie")
        .unwrap()
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_owned();
    (cookie, paired.into_inner().device_id)
}

/// Calls `MountApp` as the paired browser holding `cookie` at `origin`, or unauthenticated.
async fn mount(
    origin: &str,
    cookie: Option<&str>,
    app: &str,
    link: &str,
    project: Option<&str>,
) -> Result<String, tonic::Status> {
    mount_from_page(origin, origin, cookie, app, link, project).await
}

/// Calls `MountApp` at `server` as the paired browser holding `cookie` on a page at `page`, which
/// another computer may have served, or unauthenticated.
async fn mount_from_page(
    server: &str,
    page: &str,
    cookie: Option<&str>,
    app: &str,
    link: &str,
    project: Option<&str>,
) -> Result<String, tonic::Status> {
    let channel = tonic::transport::Endpoint::from_shared(server.to_owned())
        .unwrap()
        .connect()
        .await
        .unwrap();
    let mut request = tonic::Request::new(pb::MountAppRequest {
        app_id: app.to_owned(),
        link: link.to_owned(),
        project_id: project.map(str::to_owned),
    });
    if let Some(cookie) = cookie {
        request
            .metadata_mut()
            .insert("cookie", cookie.parse().unwrap());
        request
            .metadata_mut()
            .insert("origin", page.parse().unwrap());
    }
    AppServiceClient::new(channel)
        .mount_app(request)
        .await
        .map(|response| response.into_inner().url)
}

fn reason(status: &tonic::Status) -> ErrorReason {
    ErrorDetail::decode(status.details()).unwrap().reason()
}
