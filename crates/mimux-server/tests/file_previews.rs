#![cfg(test)]

//! Native HTML responses share file-read limits and paired-device isolation.

use std::{path::Path, process::Stdio};

use mimux_wire::{
    file_preview::{self, FilePreviewRequest},
    pb::{connection_service_client::ConnectionServiceClient, *},
};
use reqwest::{Client, StatusCode, header};

use crate::support;

// Windows cannot use `?` in file names.
const PREVIEW_FILE_NAME: &str = if cfg!(windows) {
    "review + # %.html"
} else {
    "review + # ?.html"
};
const PREVIEW_FILE_NAME_ENCODED: &str = if cfg!(windows) {
    "review%20%2B%20%23%20%25.html"
} else {
    "review%20%2B%20%23%20%3F.html"
};

fn spawn(workspace: &Path) -> support::ServerProcess {
    support::migrate_data_home(&workspace.join(".run/dev-state/data"));
    support::spawn_on_free_port(|port| {
        support::server_command(workspace, &[])
            .args(["--hermetic", "--port", &port.to_string()])
            .stdout(Stdio::piped())
            .spawn()
            .unwrap()
    })
}

async fn pair(port: u16, origin: &str) -> (String, String) {
    pair_from_page(port, origin, origin).await
}

/// Pairs a browser at `server` from a page at `page`, which another computer may have served.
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
        label: "Preview phone".to_owned(),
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

async fn mount(client: &Client, origin: &str, path: &Path, cookie: Option<&str>) -> reqwest::Url {
    mount_from_page(client, origin, origin, path, cookie).await
}

/// Mounts a preview at `server` as the browser holding `cookie` on a page at `page`, which
/// another computer may have served, or as the host.
async fn mount_from_page(
    client: &Client,
    server: &str,
    page: &str,
    path: &Path,
    cookie: Option<&str>,
) -> reqwest::Url {
    let preview = FilePreviewRequest {
        path: path.to_str().unwrap().to_owned(),
    };
    let request = client.get(format!("{server}{}", preview.mount_url()));
    let request = match cookie {
        Some(cookie) => request
            .header(header::COOKIE, cookie)
            .header(header::REFERER, format!("{page}/")),
        None => request.bearer_auth(support::test_credential()),
    };
    let response = request.send().await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    let location = response.text().await.unwrap();
    assert!(file_preview::decode_mounted_url(&location).is_some());
    reqwest::Url::parse(server)
        .unwrap()
        .join(&location)
        .unwrap()
}

#[tokio::test]
async fn native_preview_preserves_document_bytes_and_file_read_limits() {
    let workspace = tempfile::tempdir().unwrap();
    let server = spawn(workspace.path());
    let origin = format!("http://127.0.0.1:{}", server.port());
    let path = workspace.path().join(PREVIEW_FILE_NAME);
    let html = b"<!doctype html><meta charset=windows-1252><meta http-equiv=Content-Security-Policy content=\"default-src 'none'; base-uri 'none'\"><p>caf\xe9</p>";
    std::fs::write(&path, html).unwrap();
    let client = Client::new();
    let request = |path: &Path| {
        let preview = FilePreviewRequest {
            path: path.to_str().unwrap().to_owned(),
        };
        client
            .get(format!("{origin}{}", preview.url()))
            .bearer_auth(support::test_credential())
    };

    let response = request(&path).send().await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()[header::CONTENT_TYPE], "text/html");
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    assert_eq!(response.headers()[header::REFERRER_POLICY], "no-referrer");
    assert_eq!(
        response.headers()[header::X_CONTENT_TYPE_OPTIONS],
        "nosniff"
    );
    assert_eq!(
        response.headers()[header::CONTENT_SECURITY_POLICY],
        file_preview::CONTENT_SECURITY_POLICY
    );
    assert_eq!(response.bytes().await.unwrap().as_ref(), html);

    let oversized = workspace.path().join("large.html");
    std::fs::File::create(&oversized)
        .unwrap()
        .set_len(100 * 1024 * 1024 + 1)
        .unwrap();
    for (path, status) in [
        (workspace.path().join("missing.html"), StatusCode::NOT_FOUND),
        (workspace.path().to_path_buf(), StatusCode::BAD_REQUEST),
        ("relative.html".into(), StatusCode::BAD_REQUEST),
        (oversized, StatusCode::PAYLOAD_TOO_LARGE),
    ] {
        let response = request(&path).send().await.unwrap();
        assert_eq!(response.status(), status, "{}", path.display());
        assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    }
    assert_eq!(
        client
            .get(format!("{origin}{}", file_preview::PATH))
            .bearer_auth(support::test_credential())
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::BAD_REQUEST
    );
}

#[tokio::test]
async fn frame_navigation_requires_a_live_pairing_and_matching_parent_origin() {
    let workspace = tempfile::tempdir().unwrap();
    let server = spawn(workspace.path());
    let origin = format!("http://127.0.0.1:{}", server.port());
    let path = workspace.path().join("review.html");
    std::fs::write(&path, "<h1>Private review</h1>").unwrap();
    let client = Client::new();
    let preview = FilePreviewRequest {
        path: path.to_str().unwrap().to_owned(),
    };
    let url = format!("{origin}{}", preview.url());
    let request = || client.get(&url);
    assert_eq!(
        request()
            .header(header::REFERER, format!("{origin}/"))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::UNAUTHORIZED
    );

    let (cookie, device_id) = pair(server.port(), &origin).await;
    let request = || request().header(header::COOKIE, &cookie);
    let referrer = format!("{origin}/");
    assert_eq!(
        request()
            .header(header::REFERER, &referrer)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
    for denied in [
        request(),
        request().header(header::REFERER, "https://other.invalid/"),
        request()
            .header(header::REFERER, &referrer)
            .header(header::ORIGIN, "null"),
    ] {
        assert_eq!(
            denied.send().await.unwrap().status(),
            StatusCode::UNAUTHORIZED
        );
    }

    // Referer fallback must not authorize an RPC without its required Origin header.
    let channel = tonic::transport::Endpoint::from_shared(origin)
        .unwrap()
        .connect()
        .await
        .unwrap();
    let mut phone = ConnectionServiceClient::new(channel);
    let mut rpc = tonic::Request::new(ListPairedDevicesRequest {});
    rpc.metadata_mut().insert("cookie", cookie.parse().unwrap());
    rpc.metadata_mut()
        .insert("referer", referrer.parse().unwrap());
    assert_eq!(
        phone.list_paired_devices(rpc).await.unwrap_err().code(),
        tonic::Code::Unauthenticated
    );

    let mut host = ConnectionServiceClient::new(support::connect(server.port()).await);
    host.revoke_paired_device(RevokePairedDeviceRequest { device_id })
        .await
        .unwrap();
    assert_eq!(
        request()
            .header(header::REFERER, &referrer)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::UNAUTHORIZED
    );
}

#[tokio::test]
async fn mounted_previews_let_a_page_another_computer_served_embed_them() {
    let workspace = tempfile::tempdir().unwrap();
    let server = spawn(workspace.path());
    let origin = format!("http://127.0.0.1:{}", server.port());
    // Another port on the same host is the same site, like two computers in one tailnet.
    let page = format!("http://127.0.0.1:{}", server.port().wrapping_add(1));
    let path = workspace.path().join("page.html");
    std::fs::write(&path, "<h1>Page</h1>").unwrap();
    let client = Client::new();
    let (cookie, _) = pair_from_page(server.port(), &origin, &page).await;
    let url = mount_from_page(&client, &origin, &page, &path, Some(&cookie)).await;

    let response = client.get(url).send().await.unwrap();

    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response.headers()[header::CONTENT_SECURITY_POLICY],
        format!("{} {page}", file_preview::CONTENT_SECURITY_POLICY)
    );
}

#[tokio::test]
async fn mounted_previews_follow_local_links_and_pairing_revocation() {
    let workspace = tempfile::tempdir().unwrap();
    let server = spawn(workspace.path());
    let origin = format!("http://127.0.0.1:{}", server.port());
    let path = workspace.path().join(PREVIEW_FILE_NAME);
    let html = b"<!doctype html><meta http-equiv=Content-Security-Policy content=\"base-uri 'none'\"><a href=docs/chapter.html>Chapter</a>";
    std::fs::write(&path, html).unwrap();
    std::fs::create_dir(workspace.path().join("docs")).unwrap();
    std::fs::write(
        workspace.path().join("docs/chapter.html"),
        "<h1>Chapter</h1>",
    )
    .unwrap();
    let client = Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();
    let (cookie, device_id) = pair(server.port(), &origin).await;
    let url = mount(&client, &origin, &path, Some(&cookie)).await;

    // Opaque sandbox navigations send neither the app's Referer nor its session cookie.
    let response = client.get(url.clone()).send().await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response.headers()[header::CONTENT_SECURITY_POLICY],
        file_preview::CONTENT_SECURITY_POLICY
    );
    assert_eq!(response.bytes().await.unwrap().as_ref(), html);
    let chapter = url.join("docs/chapter.html").unwrap();
    let response = client.get(chapter.clone()).send().await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.text().await.unwrap(), "<h1>Chapter</h1>");
    let original = chapter
        .join(&format!("../{PREVIEW_FILE_NAME_ENCODED}"))
        .unwrap();
    assert_eq!(
        client
            .get(original)
            .send()
            .await
            .unwrap()
            .bytes()
            .await
            .unwrap()
            .as_ref(),
        html
    );

    for destination_header in ["sec-fetch-dest", file_preview::DESTINATION_HEADER] {
        let mut headers = header::HeaderMap::new();
        headers.insert("sec-fetch-dest", header::HeaderValue::from_static("empty"));
        headers.insert(
            destination_header,
            header::HeaderValue::from_static("document"),
        );
        let response = client
            .get(chapter.clone())
            .headers(headers)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response.headers()[header::VARY],
            "Sec-Fetch-Dest, x-mimux-preview-destination"
        );
        let viewer = response.text().await.unwrap();
        assert!(viewer.contains("Return to Mimux"));
        assert!(viewer.contains("Restore original"));
        assert!(viewer.contains(file_preview::FRAME_PERMISSIONS));
        assert!(viewer.contains("/audio-session.js"));
        assert!(
            viewer
                .contains("sandbox=\"allow-scripts allow-popups allow-popups-to-escape-sandbox\"")
        );
        assert!(!viewer.contains("<h1>Chapter</h1>"));
    }

    let mut host = ConnectionServiceClient::new(support::connect(server.port()).await);
    host.revoke_paired_device(RevokePairedDeviceRequest { device_id })
        .await
        .unwrap();
    let response = client.get(url).send().await.unwrap();
    assert_eq!(response.status(), StatusCode::GONE);
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    assert!(
        response
            .text()
            .await
            .unwrap()
            .contains("This preview has expired or is unavailable.")
    );
}

#[tokio::test]
async fn audio_preview_ranges_preserve_pairing_and_exact_bytes() {
    let workspace = tempfile::tempdir().unwrap();
    let server = spawn(workspace.path());
    let origin = format!("http://127.0.0.1:{}", server.port());
    let path = workspace.path().join("sound.wav");
    let bytes = b"0123456789";
    std::fs::write(&path, bytes).unwrap();
    let client = Client::new();
    let (cookie, _) = pair(server.port(), &origin).await;
    let direct = format!(
        "{origin}{}",
        FilePreviewRequest {
            path: path.to_str().unwrap().to_owned(),
        }
        .url()
    );
    let mounted = mount(&client, &origin, &path, Some(&cookie)).await;
    let partial = StatusCode::PARTIAL_CONTENT;
    let unsatisfiable = StatusCode::RANGE_NOT_SATISFIABLE;
    for url in [direct.as_str(), mounted.as_str()] {
        for (range, status, content_range, expected) in [
            ("bytes=0-1", partial, Some("bytes 0-1/10"), &bytes[..2]),
            ("bytes=4-", partial, Some("bytes 4-9/10"), &bytes[4..]),
            ("bytes=-3", partial, Some("bytes 7-9/10"), &bytes[7..]),
            ("bytes=8-99", partial, Some("bytes 8-9/10"), &bytes[8..]),
            ("bytes=-99", partial, Some("bytes 0-9/10"), bytes.as_slice()),
            ("bytes=10-", unsatisfiable, Some("bytes */10"), &b""[..]),
            ("bytes=-0", unsatisfiable, Some("bytes */10"), &b""[..]),
            ("bytes=3-1", StatusCode::OK, None, bytes.as_slice()),
            ("bytes=0-1,4-5", StatusCode::OK, None, bytes.as_slice()),
            ("nonsense", StatusCode::OK, None, bytes.as_slice()),
        ] {
            let response = client
                .get(url)
                .header(header::COOKIE, &cookie)
                .header(header::REFERER, format!("{origin}/"))
                .header(header::RANGE, range)
                .send()
                .await
                .unwrap();
            assert_eq!(response.status(), status, "{range}");
            assert_eq!(response.headers()[header::ACCEPT_RANGES], "bytes");
            assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
            assert_eq!(
                response
                    .headers()
                    .get(header::CONTENT_RANGE)
                    .map(|v| v.to_str().unwrap()),
                content_range
            );
            assert_eq!(response.bytes().await.unwrap().as_ref(), expected);
        }
        let response = client
            .get(url)
            .header(header::COOKIE, &cookie)
            .header(header::REFERER, format!("{origin}/"))
            .header(header::RANGE, "bytes=0-1")
            .header(header::IF_RANGE, "\"outdated\"")
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.bytes().await.unwrap().as_ref(), bytes);
        let response = client
            .head(url)
            .header(header::COOKIE, &cookie)
            .header(header::REFERER, format!("{origin}/"))
            .header(header::RANGE, "bytes=0-1")
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.headers()[header::CONTENT_LENGTH], "10");
        assert!(response.bytes().await.unwrap().is_empty());
    }
    let response = client
        .get(direct)
        .header(header::RANGE, "bytes=0-1")
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn opaque_preview_scripts_can_fetch_audio_only_with_a_live_directory_grant() {
    let workspace = tempfile::tempdir().unwrap();
    let server = spawn(workspace.path());
    let origin = format!("http://127.0.0.1:{}", server.port());
    let path = workspace.path().join("audition.html");
    std::fs::write(&path, "<button>Play</button>").unwrap();
    std::fs::write(workspace.path().join("sound.wav"), b"audio fixture").unwrap();
    let client = Client::new();
    let (cookie, device_id) = pair(server.port(), &origin).await;
    let url = mount(&client, &origin, &path, Some(&cookie))
        .await
        .join("sound.wav")
        .unwrap();
    let response = client
        .get(url.clone())
        .header(header::ORIGIN, "null")
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response.headers()[header::ACCESS_CONTROL_ALLOW_ORIGIN],
        "null"
    );
    assert_eq!(response.bytes().await.unwrap().as_ref(), b"audio fixture");

    let direct = format!(
        "{origin}{}",
        FilePreviewRequest {
            path: workspace
                .path()
                .join("sound.wav")
                .to_str()
                .unwrap()
                .to_owned(),
        }
        .url()
    );
    let response = client
        .get(direct)
        .header(header::ORIGIN, "null")
        .header(header::COOKIE, cookie)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    assert!(
        !response
            .headers()
            .contains_key(header::ACCESS_CONTROL_ALLOW_ORIGIN)
    );

    let mut host = ConnectionServiceClient::new(support::connect(server.port()).await);
    host.revoke_paired_device(RevokePairedDeviceRequest { device_id })
        .await
        .unwrap();
    let response = client
        .get(url)
        .header(header::ORIGIN, "null")
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::GONE);
}

#[tokio::test]
async fn mounted_preview_errors_remain_readable_and_confined_to_the_directory() {
    let workspace = tempfile::tempdir().unwrap();
    let server = spawn(workspace.path());
    let origin = format!("http://127.0.0.1:{}", server.port());
    let directory = workspace.path().join("preview");
    std::fs::create_dir(&directory).unwrap();
    let path = directory.join("index.html");
    std::fs::write(&path, "<h1>Index</h1>").unwrap();
    std::fs::write(
        workspace.path().join("private.html"),
        "private outside preview",
    )
    .unwrap();
    let client = Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();
    let url = mount(&client, &origin, &path, None).await;
    for (link, status, message) in [
        (
            "missing.html",
            StatusCode::NOT_FOUND,
            "The file was not found.",
        ),
        (
            "%2e%2e%2fprivate.html",
            StatusCode::BAD_REQUEST,
            "The link is outside this preview's directory.",
        ),
        (
            "%2fprivate.html",
            StatusCode::BAD_REQUEST,
            "The link is outside this preview's directory.",
        ),
        (
            "..%5cprivate.html",
            StatusCode::BAD_REQUEST,
            "The link is outside this preview's directory.",
        ),
        (
            "../private.html",
            StatusCode::GONE,
            "This preview has expired or is unavailable.",
        ),
        (
            ".",
            StatusCode::GONE,
            "This preview has expired or is unavailable.",
        ),
    ] {
        let response = client.get(url.join(link).unwrap()).send().await.unwrap();
        assert_eq!(response.status(), status, "{link}");
        assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
        assert_eq!(
            response.headers()[header::CONTENT_TYPE],
            "text/html; charset=utf-8"
        );
        let body = response.text().await.unwrap();
        assert!(body.contains("role=\"alert\""));
        assert!(body.contains(message), "{link}");
        assert!(body.contains("Return to Mimux"));
        assert!(!body.contains("private outside preview"));
    }
}
