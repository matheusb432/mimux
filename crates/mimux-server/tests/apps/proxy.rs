//! Grants and frames to a running app: device pairing, project paths, forwarded headers,
//! reserved paths, body limits, and redirects.

use std::time::Duration;

use axum::http::{StatusCode, header};
use mimux_wire::pb::{
    ErrorReason, PauseProjectRequest, RevokePairedDeviceRequest,
    connection_service_client::ConnectionServiceClient,
    project_service_client::ProjectServiceClient,
};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

use super::{
    ConfiguredApp, MEDIA_SIZE, StubApp, media, mount, mount_from_page, pair, pair_from_page,
    reason, spawn, write_config,
};
use crate::support;

/// A server fronting one stub app, `stub`, and a browser paired with it.
struct StubFixture {
    app: StubApp,
    server: support::ServerProcess,
    origin: String,
    cookie: String,
    device_id: String,
    workspace: tempfile::TempDir,
    sockets: tempfile::TempDir,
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
            sockets,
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
async fn mimuxs_own_refusals_are_logged_with_the_app_and_never_the_grant() {
    let fixture = StubFixture::start().await;
    let origin = fixture.origin.clone();
    let port = fixture.server.port();
    let log = fixture
        .workspace
        .path()
        .join(".run/dev-state/logs/mimux-server.jsonl");
    let logged = |message: &'static str| {
        let log = log.clone();
        async move {
            support::logged_event(&log, |event| event["fields"]["message"] == message)
                .await
                .map(|event| event["fields"].clone())
        }
    };
    let url = fixture.mount("events", None).await.unwrap();
    let grant = mimux_wire::apps::decode_mounted_url(&url)
        .unwrap()
        .0
        .expose()
        .to_owned();
    let client = reqwest::Client::new();

    let unknown = mimux_wire::apps::mounted_url(
        &mimux_models::connections::ConnectionCredential::from_bytes([7; 32]),
        &mimux_models::apps::AppLink::default(),
    );
    let gone = client
        .get(format!("{origin}{unknown}"))
        .send()
        .await
        .unwrap();
    assert_eq!(gone.status(), StatusCode::GONE);
    let unknown_logged =
        logged("refused an app frame request: its grant is unknown, expired or revoked")
            .await
            .unwrap();
    assert_eq!(unknown_logged["status"], 410);

    let elsewhere = client
        .get(format!("http://localhost:{port}{url}"))
        .send()
        .await
        .unwrap();
    assert_eq!(elsewhere.status(), StatusCode::GONE);
    let elsewhere_logged =
        logged("refused an app frame request: its grant was issued at another address")
            .await
            .unwrap();
    assert_eq!(elsewhere_logged["app"], "stub");

    let mut streams = Vec::new();
    let refused = loop {
        let response = client.get(format!("{origin}{url}")).send().await.unwrap();
        if response.status() != StatusCode::OK {
            break response;
        }
        streams.push(response);
        assert!(streams.len() <= 64, "mimux kept admitting streams");
    };
    assert_eq!(refused.status(), StatusCode::SERVICE_UNAVAILABLE);
    let capped_logged =
        logged("refused an app frame request: the app has as many requests in flight as it may")
            .await
            .unwrap();
    assert_eq!(
        (&capped_logged["app"], &capped_logged["status"]),
        (&serde_json::json!("stub"), &serde_json::json!(503))
    );
    drop(streams);

    drop(fixture.app);
    std::fs::remove_file(fixture.sockets.path().join("app.sock")).unwrap();
    // The cap answers until mimux sees the dropped streams close and returns their permits.
    let not_running = "The app is not running. Open it again from Mimux to start it.";
    let mut stopped = String::new();
    for _ in 0..100 {
        let response = client.get(format!("{origin}{url}")).send().await.unwrap();
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
        stopped = response.text().await.unwrap();
        if stopped == not_running {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(stopped, not_running);
    let stopped_logged = logged("refused an app frame request: the app is not running")
        .await
        .unwrap();
    assert_eq!(stopped_logged["app"], "stub");

    let journal = std::fs::read_to_string(&log).unwrap();
    assert!(!journal.contains(&grant), "a log line holds the grant");
}

#[tokio::test]
async fn mounts_by_one_device_share_its_grant_so_frame_urls_stay_the_same() {
    let fixture = StubFixture::start().await;
    let grant = |url: &str| {
        mimux_wire::apps::decode_mounted_url(url)
            .unwrap()
            .0
            .expose()
            .to_owned()
    };
    let first = fixture.mount("", None).await.unwrap();
    let again = fixture.mount("events", None).await.unwrap();
    assert_eq!(grant(&again), grant(&first));
    assert!(again.ends_with("/events"), "{again}");

    let (other_cookie, _) = pair(fixture.server.port(), &fixture.origin).await;
    let other = mount(&fixture.origin, Some(&other_cookie), "stub", "", None)
        .await
        .unwrap();
    assert_ne!(grant(&other), grant(&first));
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
            selection: Some(mimux_wire::pb::pause_project_request::Selection::ProjectId(
                "PA".to_owned(),
            )),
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
async fn frames_let_a_page_another_computer_served_embed_them() {
    let fixture = StubFixture::start().await;
    // Another port on the same host is the same site, like two computers in one tailnet.
    let page = format!("http://127.0.0.1:{}", fixture.server.port().wrapping_add(1));
    let (cookie, _) = pair_from_page(fixture.server.port(), &fixture.origin, &page).await;
    let url = mount_from_page(&fixture.origin, &page, Some(&cookie), "stub", "", None)
        .await
        .unwrap();

    let frame = fixture
        .frame(&reqwest::Client::new(), &url, "")
        .send()
        .await
        .unwrap();

    assert_eq!(frame.status(), StatusCode::OK);
    let embedded_policy = format!(
        "{} {page}",
        mimux_wire::file_preview::CONTENT_SECURITY_POLICY
    );
    assert_eq!(
        frame
            .headers()
            .get_all(header::CONTENT_SECURITY_POLICY)
            .iter()
            .collect::<Vec<_>>(),
        ["default-src 'self'", embedded_policy.as_str()]
    );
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
