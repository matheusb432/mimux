#![cfg(unix)]
#![allow(clippy::unwrap_used, reason = "unwrap can be used in test setup")]

//! Fronts local apps, stub HTTP servers on temporary Unix sockets, through a real server.

use std::{
    convert::Infallible,
    os::unix::{fs::PermissionsExt as _, net::UnixListener},
    path::{Path, PathBuf},
    process::Stdio,
    sync::{Arc, Mutex},
    time::Duration,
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
    PauseProjectRequest, RevokePairedDeviceRequest, app_service_client::AppServiceClient,
    connection_service_client::ConnectionServiceClient,
    project_service_client::ProjectServiceClient,
};
use prost::Message as _;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

use crate::support;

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
/// mimux must drop.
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

async fn stub_app(State(requests): State<Requests>, request: Request) -> Response {
    let (parts, body) = request.into_parts();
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
            let events = futures_util::stream::once(async {
                Ok::<_, Infallible>("event: tick\ndata: 1\n\n")
            })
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
    let mut host = ConnectionServiceClient::new(support::connect(port).await);
    let grant = host
        .issue_pairing_credential(IssuePairingCredentialRequest {
            origin: origin.to_owned(),
        })
        .await
        .unwrap()
        .into_inner();
    let mut exchange = tonic::Request::new(PairDeviceRequest {
        credential: grant.credential,
        label: "App phone".to_owned(),
    });
    exchange
        .metadata_mut()
        .insert("origin", origin.parse().unwrap());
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
    let channel = tonic::transport::Endpoint::from_shared(origin.to_owned())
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
            .insert("origin", origin.parse().unwrap());
    }
    AppServiceClient::new(channel)
        .mount_app(request)
        .await
        .map(|response| response.into_inner().url)
}

fn reason(status: &tonic::Status) -> ErrorReason {
    ErrorDetail::decode(status.details()).unwrap().reason()
}

async fn list_states(port: u16) -> Vec<(String, pb::LocalAppState)> {
    AppServiceClient::new(support::connect(port).await)
        .list_apps(pb::ListAppsRequest {})
        .await
        .unwrap()
        .into_inner()
        .apps
        .into_iter()
        .map(|app| {
            let state = app.state();
            (app.id, state)
        })
        .collect()
}

#[tokio::test]
async fn listed_apps_report_whether_their_socket_answers_without_starting_them() {
    let workspace = tempfile::tempdir().unwrap();
    let sockets = tempfile::tempdir().unwrap();
    let ready = sockets.path().join("ready.sock");
    let _listener = UnixListener::bind(&ready).unwrap();
    let stopped = sockets.path().join("stopped.sock");
    let config = write_config(
        workspace.path(),
        &[
            ConfiguredApp {
                id: "ready",
                socket: &ready,
                start: &["/bin/true"],
            },
            ConfiguredApp {
                id: "stopped",
                socket: &stopped,
                start: &["/bin/true", "stopped"],
            },
        ],
    );
    let server = spawn(workspace.path(), &config);

    let apps = AppServiceClient::new(support::connect(server.port()).await)
        .list_apps(pb::ListAppsRequest {})
        .await
        .unwrap()
        .into_inner()
        .apps;

    let listed: Vec<_> = apps
        .iter()
        .map(|app| (app.id.as_str(), app.name.as_str(), app.state()))
        .collect();
    assert_eq!(
        listed,
        [
            ("ready", "App ready", pb::LocalAppState::Ready),
            ("stopped", "App stopped", pb::LocalAppState::Stopped),
        ]
    );
    assert_eq!(apps[1].start_command, ["/bin/true", "stopped"]);
    assert!(!stopped.exists());
}

#[tokio::test]
async fn an_invalid_app_list_serves_no_apps() {
    let workspace = tempfile::tempdir().unwrap();
    let config = workspace.path().join("config.toml");
    std::fs::write(
        &config,
        support::named_config(
            "[[apps]]\nid = \"a\"\nname = \"A\"\nsocket = \"/a.sock\"\nport = 80\n",
        ),
    )
    .unwrap();
    let server = spawn(workspace.path(), &config);

    assert_eq!(list_states(server.port()).await, []);
}

/// A server fronting one stub app, `stub`, and a browser paired with it.
struct StubFixture {
    app: StubApp,
    server: support::ServerProcess,
    origin: String,
    cookie: String,
    device_id: String,
    workspace: tempfile::TempDir,
    _sockets: tempfile::TempDir,
}

impl StubFixture {
    async fn start() -> Self {
        let workspace = tempfile::tempdir().unwrap();
        let sockets = tempfile::tempdir().unwrap();
        let socket = sockets.path().join("app.sock");
        let app = StubApp::serve(&socket);
        let config = write_config(
            workspace.path(),
            &[ConfiguredApp {
                id: "stub",
                socket: &socket,
                start: &[],
            }],
        );
        let server = spawn(workspace.path(), &config);
        let origin = format!("http://127.0.0.1:{}", server.port());
        let (cookie, device_id) = pair(server.port(), &origin).await;
        Self {
            app,
            server,
            origin,
            cookie,
            device_id,
            workspace,
            _sockets: sockets,
        }
    }

    async fn mount(&self, link: &str, project: Option<&str>) -> Result<String, tonic::Status> {
        mount(&self.origin, Some(&self.cookie), "stub", link, project).await
    }

    /// A frame request carrying every header a browser or proxy might add that must not reach
    /// the app.
    fn frame(&self, client: &reqwest::Client, url: &str, path: &str) -> reqwest::RequestBuilder {
        client
            .get(format!("{}{url}{path}", self.origin))
            .header(header::ORIGIN, "null")
            .header(header::COOKIE, &self.cookie)
            .header(header::AUTHORIZATION, "Bearer secret")
            .header(header::REFERER, format!("{}{url}", self.origin))
            .header("forwarded", "for=192.0.2.1")
            .header("x-forwarded-for", "192.0.2.1")
            .header("x-forwarded-proto", "https")
            .header("tailscale-user-login", "ana@example.com")
            .header("mimux-project-path", "/forged")
            .header(header::ACCEPT_LANGUAGE, "pt-BR")
    }
}

#[tokio::test]
async fn grants_need_a_paired_device_and_work_only_at_their_address_until_revoked() {
    let fixture = StubFixture::start().await;
    let unpaired = mount(&fixture.origin, None, "stub", "", None)
        .await
        .unwrap_err();
    assert_eq!(unpaired.code(), tonic::Code::Unauthenticated);
    let unknown = mount(&fixture.origin, Some(&fixture.cookie), "other", "", None)
        .await
        .unwrap_err();
    assert_eq!(
        (unknown.code(), reason(&unknown)),
        (tonic::Code::NotFound, ErrorReason::AppNotFound)
    );
    let invalid = fixture.mount("/etc", None).await.unwrap_err();
    assert_eq!(invalid.code(), tonic::Code::InvalidArgument);

    let url = fixture.mount("events", None).await.unwrap();
    let (_, link) = mimux_wire::apps::decode_mounted_url(&url).unwrap();
    assert_eq!(link.as_ref(), "events");
    let client = reqwest::Client::new();
    let elsewhere = format!("http://localhost:{}{url}", fixture.server.port());
    assert_eq!(
        client.get(&elsewhere).send().await.unwrap().status(),
        StatusCode::GONE
    );
    let stream = || {
        client
            .get(format!("{}{url}", fixture.origin))
            .header(header::ORIGIN, "null")
    };
    let mut events = stream().send().await.unwrap();
    assert_eq!(events.status(), StatusCode::OK);
    assert_eq!(events.headers()[header::CONTENT_TYPE], "text/event-stream");
    let first = tokio::time::timeout(Duration::from_secs(5), events.chunk())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert!(String::from_utf8_lossy(&first).contains("data: 1"));

    ConnectionServiceClient::new(support::connect(fixture.server.port()).await)
        .revoke_paired_device(RevokePairedDeviceRequest {
            device_id: fixture.device_id.clone(),
        })
        .await
        .unwrap();
    let ended = tokio::time::timeout(Duration::from_secs(5), events.chunk())
        .await
        .unwrap();
    assert!(!matches!(ended, Ok(Some(_))), "{ended:?}");
    let gone = stream().send().await.unwrap();
    assert_eq!(gone.status(), StatusCode::GONE);
    assert_eq!(gone.headers()[header::ACCESS_CONTROL_ALLOW_ORIGIN], "null");
    assert_eq!(fixture.app.requests.all().len(), 1);
}

#[tokio::test]
async fn frames_carry_their_projects_path_and_never_one_the_browser_sends() {
    let fixture = StubFixture::start().await;
    let workspace = fixture.workspace.path();
    let project_directory = workspace.join("café games");
    std::fs::create_dir(&project_directory).unwrap();
    let mut projects = ProjectServiceClient::new(support::connect(fixture.server.port()).await);
    for (id, directory) in [("GA", &project_directory), ("PA", &workspace.to_path_buf())] {
        projects
            .create_project(support::create_project_request(&support::new_project(
                id,
                id,
                directory,
                &id.to_lowercase(),
            )))
            .await
            .unwrap();
    }
    projects
        .pause_project(PauseProjectRequest {
            project_id: "PA".to_owned(),
        })
        .await
        .unwrap();
    for project in ["ZZ", "PA"] {
        let missing = fixture.mount("", Some(project)).await.unwrap_err();
        assert_eq!(
            (missing.code(), reason(&missing)),
            (tonic::Code::NotFound, ErrorReason::ProjectNotFound),
            "{project}"
        );
    }
    let scoped = fixture.mount("", Some("GA")).await.unwrap();
    let unscoped = fixture.mount("", None).await.unwrap();
    let client = reqwest::Client::new();

    let page = fixture
        .frame(&client, &scoped, "rounds/caf%C3%A9/?view=a%20b")
        .send()
        .await
        .unwrap();
    assert_eq!(page.status(), StatusCode::OK);
    let received = fixture.app.requests.last();
    assert_eq!(received.target, "/rounds/caf%C3%A9/?view=a%20b");
    let expected_path = mimux_wire::apps::encode_project_path(
        &mimux_models::apps::AppPath::normalize(project_directory.to_str().unwrap()).unwrap(),
    );
    assert!(
        expected_path.contains("caf%C3%A9%20games"),
        "{expected_path}"
    );
    assert_eq!(
        received
            .headers
            .get_all("mimux-project-path")
            .iter()
            .collect::<Vec<_>>(),
        [expected_path.as_str()]
    );

    fixture.frame(&client, &unscoped, "").send().await.unwrap();
    assert!(
        !fixture
            .app
            .requests
            .last()
            .headers
            .contains_key("mimux-project-path")
    );
}

#[tokio::test]
async fn frames_reach_the_app_with_only_allowed_headers_and_answers_keep_its_sandbox() {
    let fixture = StubFixture::start().await;
    let url = fixture.mount("", None).await.unwrap();
    let client = reqwest::Client::new();

    let page = fixture.frame(&client, &url, "").send().await.unwrap();

    let received = fixture.app.requests.last();
    for name in [
        "cookie",
        "authorization",
        "referer",
        "origin",
        "forwarded",
        "x-forwarded-for",
        "x-forwarded-proto",
        "tailscale-user-login",
        "mimux-project-path",
    ] {
        assert!(
            !received.headers.contains_key(name),
            "{name} reached the app"
        );
    }
    assert_eq!(received.headers["mimux-apps-version"], "1");
    assert_eq!(received.headers[header::HOST], "localhost");
    assert_eq!(received.headers[header::ACCEPT_LANGUAGE], "pt-BR");
    let headers = page.headers();
    for name in [
        header::SET_COOKIE,
        header::ACCESS_CONTROL_ALLOW_CREDENTIALS,
        header::SERVER,
        header::STRICT_TRANSPORT_SECURITY,
    ] {
        assert!(!headers.contains_key(&name), "{name} reached the browser");
    }
    assert_eq!(
        headers
            .get_all(header::ACCESS_CONTROL_ALLOW_ORIGIN)
            .iter()
            .collect::<Vec<_>>(),
        ["null"]
    );
    assert_eq!(
        headers
            .get_all(header::CONTENT_SECURITY_POLICY)
            .iter()
            .collect::<Vec<_>>(),
        [
            "default-src 'self'",
            mimux_wire::file_preview::CONTENT_SECURITY_POLICY
        ]
    );
    assert_eq!(headers[header::REFERRER_POLICY], "no-referrer");
    assert_eq!(headers[header::X_CONTENT_TYPE_OPTIONS], "nosniff");
    assert_eq!(headers[header::CACHE_CONTROL], "no-store");
}

#[tokio::test]
async fn mimux_answers_preflights_reserved_paths_and_other_methods_itself() {
    let fixture = StubFixture::start().await;
    let url = fixture.mount("", None).await.unwrap();
    let client = reqwest::Client::new();

    let reserved = fixture
        .frame(&client, &url, "mimux/v1/items")
        .send()
        .await
        .unwrap();
    let preflight = client
        .request(
            reqwest::Method::OPTIONS,
            format!("{}{url}echo", fixture.origin),
        )
        .header(header::ORIGIN, "null")
        .header(header::ACCESS_CONTROL_REQUEST_METHOD, "POST")
        .header(header::ACCESS_CONTROL_REQUEST_HEADERS, "content-type")
        .send()
        .await
        .unwrap();
    let unsupported = client
        .put(format!("{}{url}echo", fixture.origin))
        .send()
        .await
        .unwrap();

    assert_eq!(reserved.status(), StatusCode::NOT_FOUND);
    assert_eq!(preflight.status(), StatusCode::NO_CONTENT);
    let allowed = preflight.headers();
    assert_eq!(allowed[header::ACCESS_CONTROL_ALLOW_ORIGIN], "null");
    assert!(
        allowed[header::ACCESS_CONTROL_ALLOW_METHODS]
            .to_str()
            .unwrap()
            .contains("PATCH")
    );
    assert!(!allowed.contains_key(header::ACCESS_CONTROL_ALLOW_CREDENTIALS));
    assert_eq!(unsupported.status(), StatusCode::METHOD_NOT_ALLOWED);
    assert_eq!(fixture.app.requests.all().len(), 0);
}

#[tokio::test]
async fn bodies_stream_both_ways_within_their_bounds() {
    let fixture = StubFixture::start().await;
    let origin = &fixture.origin;
    let url = fixture.mount("", None).await.unwrap();
    let client = reqwest::Client::new();

    let ranged = client
        .get(format!("{origin}{url}media"))
        .header(header::RANGE, "bytes=100-1123")
        .send()
        .await
        .unwrap();
    assert_eq!(ranged.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(
        ranged.headers()[header::CONTENT_RANGE],
        format!("bytes 100-1123/{MEDIA_SIZE}")
    );
    assert_eq!(ranged.headers()[header::ACCEPT_RANGES], "bytes");
    assert_eq!(ranged.bytes().await.unwrap(), media()[100..=1123]);

    let note = br#"{"group":"birds","text":"brighter"}"#;
    let echoed = client
        .post(format!("{origin}{url}echo"))
        .header(header::CONTENT_TYPE, "application/json")
        .body(note.to_vec())
        .send()
        .await
        .unwrap();
    assert_eq!(echoed.status(), StatusCode::OK);
    assert_eq!(echoed.bytes().await.unwrap().as_ref(), note);
    let received = fixture.app.requests.last();
    assert_eq!(
        (received.method.as_str(), received.body.as_slice()),
        ("POST", &note[..])
    );

    let requests_seen = fixture.app.requests.all().len();
    let echo = format!("{url}echo");
    let oversized = |framing| post_status(fixture.server.port(), &echo, 2 * 1024 * 1024, framing);
    assert_eq!(oversized(BodyFraming::Declared).await, 413);
    assert_eq!(fixture.app.requests.all().len(), requests_seen);
    // An undeclared length streams until it passes the bound, so the app sees its start.
    assert_eq!(oversized(BodyFraming::Chunked).await, 413);
}

#[tokio::test]
async fn foreign_redirects_fail_and_documents_open_in_the_viewer() {
    let fixture = StubFixture::start().await;
    let url = fixture.mount("", None).await.unwrap();
    let client = reqwest::Client::new();

    let redirected = client
        .get(format!("{}{url}absolute", fixture.origin))
        .send()
        .await
        .unwrap();
    let viewer = client
        .get(format!("{}{url}rounds/", fixture.origin))
        .header("x-mimux-preview-destination", "document")
        .send()
        .await
        .unwrap();

    assert_eq!(redirected.status(), StatusCode::BAD_GATEWAY);
    assert_eq!(viewer.status(), StatusCode::OK);
    let html = viewer.text().await.unwrap();
    assert!(html.contains("Return to Mimux"), "{html}");
    assert!(html.contains(&format!("src=\"{url}rounds/\"")), "{html}");
    assert!(html.contains("sandbox=\"allow-scripts allow-popups allow-popups-to-escape-sandbox\""));
    assert_eq!(fixture.app.requests.all().len(), 1);
}

#[derive(Clone, Copy, Debug)]
enum BodyFraming {
    Declared,
    Chunked,
}

/// Posts `size` bytes framed as `framing` and returns the status, which may arrive before the
/// whole body is sent.
async fn post_status(port: u16, path: &str, size: usize, framing: BodyFraming) -> u16 {
    let stream = tokio::net::TcpStream::connect(("127.0.0.1", port))
        .await
        .unwrap();
    let length = match framing {
        BodyFraming::Declared => format!("Content-Length: {size}"),
        BodyFraming::Chunked => "Transfer-Encoding: chunked".to_owned(),
    };
    let head = format!("POST {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n{length}\r\n\r\n");
    let (mut reader, mut writer) = stream.into_split();
    let writing = tokio::spawn(async move {
        if writer.write_all(head.as_bytes()).await.is_err() {
            return;
        }
        let chunk = vec![b'a'; 64 * 1024];
        for _ in 0..size / chunk.len() {
            let framed = match framing {
                BodyFraming::Declared => chunk.clone(),
                BodyFraming::Chunked => {
                    let mut framed = format!("{:x}\r\n", chunk.len()).into_bytes();
                    framed.extend_from_slice(&chunk);
                    framed.extend_from_slice(b"\r\n");
                    framed
                }
            };
            if writer.write_all(&framed).await.is_err() {
                return;
            }
        }
        if matches!(framing, BodyFraming::Chunked) {
            let _ = writer.write_all(b"0\r\n\r\n").await;
        }
    });
    let mut response = vec![0; 64];
    let read = tokio::time::timeout(Duration::from_secs(10), reader.read(&mut response))
        .await
        .unwrap()
        .unwrap();
    writing.abort();
    let status_line = String::from_utf8_lossy(&response[..read]).into_owned();
    let status = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|status| status.parse().ok());
    assert!(status.is_some(), "no status in {status_line:?}");
    status.unwrap()
}

async fn serve_once_started(starts: PathBuf, socket: PathBuf) -> StubApp {
    while !starts.exists() {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    StubApp::serve(&socket)
}

#[tokio::test]
async fn opening_a_stopped_app_starts_it_once_a_minute_and_frames_never_start_it() {
    let workspace = tempfile::tempdir().unwrap();
    let sockets = tempfile::tempdir().unwrap();
    let socket = sockets.path().join("lazy.sock");
    let starts = sockets.path().join("starts");
    let start = sockets.path().join("start.sh");
    std::fs::write(
        &start,
        format!("#!/bin/sh\nprintf 'start\\n' >> '{}'\n", starts.display()),
    )
    .unwrap();
    std::fs::set_permissions(&start, std::fs::Permissions::from_mode(0o755)).unwrap();
    let broken = sockets.path().join("broken.sock");
    let config = write_config(
        workspace.path(),
        &[
            ConfiguredApp {
                id: "lazy",
                socket: &socket,
                start: &[start.to_str().unwrap()],
            },
            ConfiguredApp {
                id: "broken",
                socket: &broken,
                start: &["/bin/sh", "-c", "exit 3"],
            },
            ConfiguredApp {
                id: "manual",
                socket: &sockets.path().join("manual.sock"),
                start: &[],
            },
        ],
    );
    let server = spawn(workspace.path(), &config);
    let origin = format!("http://127.0.0.1:{}", server.port());
    let (cookie, _) = pair(server.port(), &origin).await;
    // The start command only records that it ran; the test serves the socket once it has.
    let serving = tokio::spawn(serve_once_started(starts.clone(), socket.clone()));

    let url = mount(&origin, Some(&cookie), "lazy", "", None)
        .await
        .unwrap();
    let app = serving.await.unwrap();
    assert_eq!(std::fs::read_to_string(&starts).unwrap(), "start\n");
    let client = reqwest::Client::new();
    assert_eq!(
        client
            .get(format!("{origin}{url}"))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );

    drop(app);
    std::fs::remove_file(&socket).unwrap();
    let stopped = client.get(format!("{origin}{url}")).send().await.unwrap();
    assert_eq!(stopped.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert!(stopped.headers().contains_key(header::RETRY_AFTER));
    let again = mount(&origin, Some(&cookie), "lazy", "", None)
        .await
        .unwrap_err();
    assert_eq!(
        (again.code(), reason(&again)),
        (tonic::Code::Unavailable, ErrorReason::AppStopped)
    );
    assert_eq!(std::fs::read_to_string(&starts).unwrap(), "start\n");

    let failed = mount(&origin, Some(&cookie), "broken", "", None)
        .await
        .unwrap_err();
    assert_eq!(
        (failed.code(), reason(&failed)),
        (tonic::Code::Unavailable, ErrorReason::AppStartFailed)
    );
    let manual = mount(&origin, Some(&cookie), "manual", "", None)
        .await
        .unwrap_err();
    assert_eq!(reason(&manual), ErrorReason::AppStopped);
    assert_eq!(
        list_states(server.port()).await,
        [
            ("lazy".to_owned(), pb::LocalAppState::Stopped),
            ("broken".to_owned(), pb::LocalAppState::StartFailed),
            ("manual".to_owned(), pb::LocalAppState::Stopped),
        ]
    );
}

const ICON_SVG: &str = "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 1 1\"/>";

/// An app whose items feed sends `snapshot` and stays open until the stub stops, and whose icon
/// is `icon`; it records the headers of each feed request.
struct FeedStub {
    feeds: Arc<Mutex<Vec<HeaderMap>>>,
    stopping: tokio_util::sync::CancellationToken,
    task: tokio::task::JoinHandle<()>,
}

#[derive(Clone)]
struct FeedStubState {
    snapshot: String,
    icon: Vec<u8>,
    feeds: Arc<Mutex<Vec<HeaderMap>>>,
    stopping: tokio_util::sync::CancellationToken,
}

impl FeedStub {
    fn serve(socket: &Path, snapshot: String, icon: Vec<u8>) -> Self {
        let listener = tokio::net::UnixListener::bind(socket).unwrap();
        let feeds = Arc::new(Mutex::new(Vec::new()));
        let stopping = tokio_util::sync::CancellationToken::new();
        let state = FeedStubState {
            snapshot,
            icon,
            feeds: Arc::clone(&feeds),
            stopping: stopping.clone(),
        };
        let router = axum::Router::new()
            .route(
                "/mimux/v1/items",
                axum::routing::get(
                    |State(state): State<FeedStubState>, headers: HeaderMap| async move {
                        state.feeds.lock().unwrap().push(headers);
                        let event = format!("event: items\ndata: {}\n\n", state.snapshot);
                        let events =
                            futures_util::stream::once(async move { Ok::<_, Infallible>(event) })
                                .chain(futures_util::stream::pending())
                                .take_until(state.stopping.cancelled_owned());
                        (
                            [(header::CONTENT_TYPE, "text/event-stream")],
                            Body::from_stream(events),
                        )
                    },
                ),
            )
            .route(
                "/mimux/v1/icon",
                axum::routing::get(|State(state): State<FeedStubState>| async move {
                    ([(header::CONTENT_TYPE, "image/svg+xml")], state.icon)
                }),
            )
            .with_state(state);
        let task = tokio::spawn(async move {
            axum::serve(listener, router).await.unwrap();
        });
        Self {
            feeds,
            stopping,
            task,
        }
    }

    /// Ends the open feeds, stops serving, and removes the socket.
    fn stop(self, socket: &Path) {
        self.stopping.cancel();
        self.task.abort();
        std::fs::remove_file(socket).unwrap();
    }
}

fn items_snapshot(path: &Path) -> String {
    serde_json::json!({
        "count_label": {"one": "round", "other": "rounds"},
        "items": [{
            "id": "birdsong/2",
            "title": "Birdsong, round 2",
            "state": "needs_you",
            "since": "2026-11-03T20:00:00Z",
            "path": path,
            "link": "rounds/birdsong/2/",
        }, {
            "id": "elsewhere/1",
            "title": "Elsewhere, round 1",
            "state": "done",
            "path": "/elsewhere",
            "link": "rounds/elsewhere/1/",
        }],
    })
    .to_string()
}

/// Follows the app items stream, keeping each app's latest response.
struct AppItemsWatch {
    stream: support::streaming::ClientStream,
    apps: std::collections::HashMap<String, pb::AppItems>,
}

impl AppItemsWatch {
    async fn open(port: u16) -> Self {
        let stream = support::open_stream(
            port,
            pb::stream_open::Request::AppItems(pb::WatchAppItemsRequest { summary: false }),
        )
        .await;
        Self {
            stream,
            apps: std::collections::HashMap::new(),
        }
    }

    /// Reads responses until `app`'s latest satisfies `wanted`, within ten seconds.
    async fn until(&mut self, app: &str, wanted: impl Fn(&pb::AppItems) -> bool) -> pb::AppItems {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        loop {
            if let Some(items) = self.apps.get(app).filter(|items| wanted(items)) {
                return items.clone();
            }
            let response = tokio::time::timeout_at(
                deadline,
                self.stream.message::<pb::WatchAppItemsResponse>(),
            )
            .await;
            assert!(
                response.is_ok(),
                "{app} never matched; last {:?}",
                self.apps.get(app)
            );
            let items = response.unwrap().unwrap().unwrap().app.unwrap();
            self.apps.insert(items.app_id.clone(), items);
        }
    }
}

fn item_projects(items: &pb::AppItems) -> Vec<(&str, Option<&str>)> {
    items
        .items
        .iter()
        .map(|item| (item.id.as_str(), item.project_id.as_deref()))
        .collect()
}

/// A server fronting `rounds`, whose feed files an item under `games/birdsong` and whose start
/// command would leave `starts`, and `large`, whose icon passes the bound; with projects `GA` at
/// `games` and `OT` at `other`.
struct ItemsFixture {
    stub: FeedStub,
    _large: FeedStub,
    server: support::ServerProcess,
    socket: PathBuf,
    starts: PathBuf,
    birdsong: PathBuf,
    _workspace: tempfile::TempDir,
    _sockets: tempfile::TempDir,
}

impl ItemsFixture {
    async fn start() -> Self {
        let workspace = tempfile::tempdir().unwrap();
        let sockets = tempfile::tempdir().unwrap();
        let socket = sockets.path().join("items.sock");
        let large_socket = sockets.path().join("large.sock");
        let starts = sockets.path().join("starts");
        let games = workspace.path().join("games");
        let birdsong = games.join("birdsong");
        let other = workspace.path().join("other");
        std::fs::create_dir_all(&birdsong).unwrap();
        std::fs::create_dir(&other).unwrap();
        let touch = format!("touch '{}'", starts.display());
        let config = write_config(
            workspace.path(),
            &[
                ConfiguredApp {
                    id: "rounds",
                    socket: &socket,
                    start: &["/bin/sh", "-c", &touch],
                },
                ConfiguredApp {
                    id: "large",
                    socket: &large_socket,
                    start: &[],
                },
            ],
        );
        let stub = FeedStub::serve(
            &socket,
            items_snapshot(&birdsong.join("sfx")),
            ICON_SVG.into(),
        );
        let large = FeedStub::serve(
            &large_socket,
            r#"{"items":[]}"#.to_owned(),
            format!("<svg>{}</svg>", " ".repeat(64 * 1024)).into(),
        );
        let server = spawn(workspace.path(), &config);
        let mut projects = ProjectServiceClient::new(support::connect(server.port()).await);
        for (id, directory) in [("GA", &games), ("OT", &other)] {
            projects
                .create_project(support::create_project_request(&support::new_project(
                    id,
                    id,
                    directory,
                    &id.to_lowercase(),
                )))
                .await
                .unwrap();
        }
        Self {
            stub,
            _large: large,
            server,
            socket,
            starts,
            birdsong,
            _workspace: workspace,
            _sockets: sockets,
        }
    }
}

#[tokio::test]
async fn details_follow_apps_items_under_their_projects_without_starting_apps() {
    let ItemsFixture {
        stub,
        _large,
        server,
        socket,
        starts,
        birdsong,
        _workspace,
        _sockets,
    } = ItemsFixture::start().await;
    let mut projects = ProjectServiceClient::new(support::connect(server.port()).await);
    let mut watch = AppItemsWatch::open(server.port()).await;
    let followed = watch
        .until("rounds", |items| {
            items.icon.is_some()
                && item_projects(items).first() == Some(&("birdsong/2", Some("GA")))
        })
        .await;
    assert_eq!(followed.state(), pb::AppItemsFeedState::Following);
    assert_eq!(item_projects(&followed)[1], ("elsewhere/1", None));
    assert_eq!(followed.count_label.unwrap().other, "rounds");
    assert_eq!(followed.items[0].state(), pb::AppItemState::NeedsYou);
    assert_eq!(
        followed.items[0].since_unix_micros,
        Some(1_793_736_000_000_000)
    );
    let icon = followed.icon.unwrap();
    assert_eq!(
        (icon.format(), icon.data.as_slice()),
        (pb::AppIconFormat::Svg, ICON_SVG.as_bytes())
    );
    let large = watch
        .until("large", |items| {
            items.state() == pb::AppItemsFeedState::Following
        })
        .await;
    assert!(large.icon.is_none(), "an icon past 64 KiB is dropped");
    let feed_request = stub.feeds.lock().unwrap()[0].clone();
    assert_eq!(feed_request[header::ACCEPT], "text/event-stream");
    assert_eq!(feed_request[header::HOST], "localhost");
    assert_eq!(feed_request["mimux-apps-version"], "1");

    projects
        .update_project(pb::UpdateProjectRequest {
            project_id: "OT".to_owned(),
            changes: Some(pb::ProjectChanges {
                directory: Some(birdsong.to_str().unwrap().to_owned()),
                ..Default::default()
            }),
            acknowledged_warnings: vec![pb::ProjectUpdateWarning::DirectoryRenamed.into()],
        })
        .await
        .unwrap();
    watch
        .until("rounds", |items| {
            item_projects(items).first() == Some(&("birdsong/2", Some("OT")))
        })
        .await;

    stub.stop(&socket);
    let stopped = watch
        .until("rounds", |items| {
            items.state() == pb::AppItemsFeedState::Unreachable
        })
        .await;
    assert_eq!(stopped.items, []);
    assert!(stopped.icon.is_some(), "the last good icon stays");
    let listed = AppServiceClient::new(support::connect(server.port()).await)
        .list_apps(pb::ListAppsRequest {})
        .await
        .unwrap()
        .into_inner();
    assert!(listed.apps[0].icon.is_some());

    let _returned = FeedStub::serve(
        &socket,
        items_snapshot(&birdsong.join("sfx")),
        ICON_SVG.into(),
    );
    watch
        .until("rounds", |items| {
            items.state() == pb::AppItemsFeedState::Following && !items.items.is_empty()
        })
        .await;
    assert!(!starts.exists(), "following items never starts an app");
}

/// An app that answers every reveal with `status` and records each request.
fn serve_reveals(socket: &Path, status: StatusCode) -> (Requests, tokio::task::JoinHandle<()>) {
    let listener = tokio::net::UnixListener::bind(socket).unwrap();
    let requests = Requests::default();
    let router = axum::Router::new()
        .route(
            "/mimux/v1/reveal",
            axum::routing::post(
                move |State(requests): State<Requests>, request: Request| async move {
                    let (parts, body) = request.into_parts();
                    let body = axum::body::to_bytes(body, 64 * 1024).await.unwrap();
                    requests.0.lock().unwrap().push(Received {
                        method: parts.method.to_string(),
                        target: parts.uri.to_string(),
                        headers: parts.headers,
                        body: body.to_vec(),
                    });
                    status
                },
            ),
        )
        .with_state(requests.clone());
    let task = tokio::spawn(async move {
        axum::serve(listener, router).await.unwrap();
    });
    (requests, task)
}

#[tokio::test]
async fn reveals_ask_the_app_to_show_the_link_and_say_why_it_could_not() {
    let workspace = tempfile::tempdir().unwrap();
    let sockets = tempfile::tempdir().unwrap();
    let [shows, gone, headless, stopped] = ["shows", "gone", "headless", "stopped"]
        .map(|id| sockets.path().join(format!("{id}.sock")));
    let (requests, _shows) = serve_reveals(&shows, StatusCode::NO_CONTENT);
    let (_, _gone) = serve_reveals(&gone, StatusCode::NOT_FOUND);
    let (_, _headless) = serve_reveals(&headless, StatusCode::SERVICE_UNAVAILABLE);
    let starts = sockets.path().join("starts");
    let touch = format!("touch '{}'", starts.display());
    let config = write_config(
        workspace.path(),
        &[
            ConfiguredApp {
                id: "shows",
                socket: &shows,
                start: &[],
            },
            ConfiguredApp {
                id: "gone",
                socket: &gone,
                start: &[],
            },
            ConfiguredApp {
                id: "headless",
                socket: &headless,
                start: &[],
            },
            ConfiguredApp {
                id: "stopped",
                socket: &stopped,
                start: &["/bin/sh", "-c", &touch],
            },
        ],
    );
    let server = spawn(workspace.path(), &config);
    let mut apps = AppServiceClient::new(support::connect(server.port()).await);
    let reveal = |app_id: &str, link: &str| pb::RevealAppRequest {
        app_id: app_id.to_owned(),
        link: link.to_owned(),
    };

    apps.reveal_app(reveal("shows", "rounds/birdsong/2@gus/"))
        .await
        .unwrap();
    let received = requests.last();
    assert_eq!(
        (received.method.as_str(), received.target.as_str()),
        ("POST", "/mimux/v1/reveal")
    );
    assert_eq!(received.headers[header::HOST], "localhost");
    assert_eq!(received.headers[header::CONTENT_TYPE], "application/json");
    assert_eq!(received.headers["mimux-apps-version"], "1");
    let body: serde_json::Value = serde_json::from_slice(&received.body).unwrap();
    assert_eq!(body, serde_json::json!({"link": "rounds/birdsong/2@gus/"}));

    let failures = [
        (
            "gone",
            "rounds/x/1/",
            tonic::Code::NotFound,
            ErrorReason::AppLinkNotFound,
        ),
        (
            "headless",
            "",
            tonic::Code::Unavailable,
            ErrorReason::AppWindowUnavailable,
        ),
        (
            "stopped",
            "",
            tonic::Code::Unavailable,
            ErrorReason::AppStopped,
        ),
        (
            "missing",
            "",
            tonic::Code::NotFound,
            ErrorReason::AppNotFound,
        ),
    ];
    for (app_id, link, code, expected) in failures {
        let error = apps.reveal_app(reveal(app_id, link)).await.unwrap_err();
        assert_eq!((error.code(), reason(&error)), (code, expected), "{app_id}");
    }
    let error = apps
        .reveal_app(reveal("shows", "../escape"))
        .await
        .unwrap_err();
    assert_eq!(error.code(), tonic::Code::InvalidArgument);
    assert_eq!(requests.all().len(), 1, "an invalid link reaches no app");
    assert!(
        !stopped.exists() && !starts.exists(),
        "revealing never starts an app"
    );
}
