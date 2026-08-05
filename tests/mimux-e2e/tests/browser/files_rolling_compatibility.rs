//! Rolling compatibility between an installed Files client and the server protocol.

use std::{
    net::SocketAddr,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering},
    },
};

use anyhow::Result;
use mimux_e2e::{browser::Engine, dist_dir, handles, poll};
use playwright_rs::{
    expect,
    protocol::{AriaRole, BrowserContext, GetByRoleOptions},
};

use crate::support::{Spec, get_button};

const MODE_V2: u8 = 0;
const MODE_V1_SHELL: u8 = 1;
const MODE_V1_WITH_RETAINED_SHELL: u8 = 2;

#[tokio::test]
async fn retained_v2_client_reloads_into_the_v1_server_shell() -> Result<()> {
    if Engine::from_env() == Engine::Webkit {
        eprintln!("skipping files_rolling_compatibility: WebKit exposes no service worker");
        return Ok(());
    }
    let Some(spec) = Spec::start("files_rolling_compatibility_reload").await? else {
        return Ok(());
    };
    let server = RollingServer::serve(dist_dir()).await?;
    let page = &spec.session.page;
    let load_count = Arc::new(AtomicU64::new(0));
    let service_worker_seen = Arc::new(AtomicBool::new(false));

    let outcome = async {
        let load_count_for_event = Arc::clone(&load_count);
        page.on_load(move || {
            load_count_for_event.fetch_add(1, Ordering::SeqCst);
            async { Ok(()) }
        })
        .await?;
        let service_worker_seen_for_event = Arc::clone(&service_worker_seen);
        spec.session
            .context
            .on_serviceworker(move |_| {
                service_worker_seen_for_event.store(true, Ordering::SeqCst);
                async { Ok(()) }
            })
            .await?;
        page.goto(&server.origin(), None).await?;
        wait_for_service_worker(&spec.session.context, &service_worker_seen).await?;

        server.set_mode(MODE_V1_SHELL);
        page.locator(handles::FILES_TAB_BUTTON).click(None).await?;

        expect(
            page.get_by_role(
                AriaRole::Main,
                Some(
                    GetByRoleOptions::default()
                        .name("Legacy application")
                        .exact(true),
                ),
            ),
        )
        .to_be_visible()
        .await?;
        assert_eq!(load_count.load(Ordering::SeqCst), 2);
        Ok(())
    }
    .await;

    spec.finish(outcome).await
}

#[tokio::test]
async fn repeated_v1_mismatch_stops_reloading_and_offers_recovery() -> Result<()> {
    if Engine::from_env() == Engine::Webkit {
        eprintln!("skipping files_rolling_compatibility: WebKit exposes no service worker");
        return Ok(());
    }
    let Some(spec) = Spec::start("files_rolling_compatibility_recovery").await? else {
        return Ok(());
    };
    let server = RollingServer::serve(dist_dir()).await?;
    let page = &spec.session.page;
    let load_count = Arc::new(AtomicU64::new(0));
    let service_worker_seen = Arc::new(AtomicBool::new(false));

    let outcome = async {
        let load_count_for_event = Arc::clone(&load_count);
        page.on_load(move || {
            load_count_for_event.fetch_add(1, Ordering::SeqCst);
            async { Ok(()) }
        })
        .await?;
        let service_worker_seen_for_event = Arc::clone(&service_worker_seen);
        spec.session
            .context
            .on_serviceworker(move |_| {
                service_worker_seen_for_event.store(true, Ordering::SeqCst);
                async { Ok(()) }
            })
            .await?;
        page.goto(&server.origin(), None).await?;
        wait_for_service_worker(&spec.session.context, &service_worker_seen).await?;

        server.set_mode(MODE_V1_WITH_RETAINED_SHELL);
        page.locator(handles::FILES_TAB_BUTTON).click(None).await?;
        poll::until("one compatibility reload", poll::TIMEOUT, || async {
            Ok(load_count.load(Ordering::SeqCst) == 2)
        })
        .await?;

        expect(page.locator(handles::APP_ROOT))
            .to_be_visible()
            .await?;
        page.locator(handles::FILES_TAB_BUTTON).click(None).await?;
        expect(page.get_by_text("Files need a compatible application version.", true))
            .to_be_visible()
            .await?;
        expect(get_button(page, "Reload app"))
            .to_be_visible()
            .await?;
        assert_eq!(load_count.load(Ordering::SeqCst), 2);
        Ok(())
    }
    .await;

    spec.finish(outcome).await
}

async fn wait_for_service_worker(
    context: &BrowserContext,
    service_worker_seen: &AtomicBool,
) -> Result<()> {
    poll::until(
        "the rolling client to register its service worker",
        poll::TIMEOUT,
        || async {
            Ok(service_worker_seen.load(Ordering::SeqCst) || !context.service_workers().is_empty())
        },
    )
    .await
}

struct RollingServer {
    address: SocketAddr,
    mode: Arc<AtomicU8>,
    shutdown: Option<tokio::sync::oneshot::Sender<()>>,
}

impl RollingServer {
    async fn serve(root: PathBuf) -> Result<Self> {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let address = listener.local_addr()?;
        let mode = Arc::new(AtomicU8::new(MODE_V2));
        let mode_for_server = mode.clone();
        let (shutdown, mut stop) = tokio::sync::oneshot::channel();
        tokio::spawn(async move {
            loop {
                let accepted = tokio::select! {
                    result = listener.accept() => result,
                    _ = &mut stop => return,
                };
                let Ok((stream, _)) = accepted else { return };
                let root = root.clone();
                let mode = mode_for_server.clone();
                tokio::spawn(async move {
                    let _ = answer(stream, &root, mode.load(Ordering::Acquire)).await;
                });
            }
        });
        Ok(Self {
            address,
            mode,
            shutdown: Some(shutdown),
        })
    }

    fn origin(&self) -> String {
        format!("http://{}", self.address)
    }

    fn set_mode(&self, mode: u8) {
        self.mode.store(mode, Ordering::Release);
    }
}

impl Drop for RollingServer {
    fn drop(&mut self) {
        if let Some(shutdown) = self.shutdown.take() {
            let _ = shutdown.send(());
        }
    }
}

async fn answer(mut stream: tokio::net::TcpStream, root: &Path, mode: u8) -> Result<()> {
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

    let mut buffer = vec![0_u8; 8192];
    let read = stream.read(&mut buffer).await?;
    let request = String::from_utf8_lossy(&buffer[..read]);
    let path = request
        .split_whitespace()
        .nth(1)
        .unwrap_or("/")
        .split('?')
        .next()
        .unwrap_or("/");

    let response = if path == "/fs/v2/compatibility" {
        if mode == MODE_V2 {
            response(
                "204 No Content",
                "application/octet-stream",
                &[],
                &[("x-mimux-files-api-version", "2")],
            )
        } else {
            response(
                "404 Not Found",
                "text/plain; charset=utf-8",
                b"not found",
                &[],
            )
        }
    } else if path == "/profiles" {
        response(
            "200 OK",
            "application/json",
            br#"{"active_profile":null,"profiles":[]}"#,
            &[],
        )
    } else if path == "/" && mode == MODE_V1_SHELL {
        response(
            "200 OK",
            "text/html; charset=utf-8",
            br#"<!doctype html><main aria-label="Legacy application">Legacy application</main>"#,
            &[],
        )
    } else {
        static_response(root, path).await
    };

    stream.write_all(&response).await?;
    stream.flush().await?;
    Ok(())
}

async fn static_response(root: &Path, path: &str) -> Vec<u8> {
    let relative = if path == "/" {
        "index.html"
    } else {
        path.trim_start_matches('/')
    };
    let target = root.join(relative);
    if !target.starts_with(root) || relative.contains("..") {
        return response(
            "404 Not Found",
            "text/plain; charset=utf-8",
            b"not found",
            &[],
        );
    }
    let Ok(body) = tokio::fs::read(&target).await else {
        return response(
            "404 Not Found",
            "text/plain; charset=utf-8",
            b"not found",
            &[],
        );
    };
    let content_type = match target.extension().and_then(|value| value.to_str()) {
        Some("css") => "text/css; charset=utf-8",
        Some("html") => "text/html; charset=utf-8",
        Some("js") => "text/javascript; charset=utf-8",
        Some("png") => "image/png",
        Some("svg") => "image/svg+xml; charset=utf-8",
        Some("wasm") => "application/wasm",
        Some("webmanifest") => "application/manifest+json; charset=utf-8",
        _ => "application/octet-stream",
    };
    response("200 OK", content_type, &body, &[])
}

fn response(status: &str, content_type: &str, body: &[u8], headers: &[(&str, &str)]) -> Vec<u8> {
    let mut head = format!(
        "HTTP/1.1 {status}\r\ncontent-type: {content_type}\r\ncontent-length: {}\r\nconnection: close\r\n",
        body.len()
    );
    for (name, value) in headers {
        head.push_str(name);
        head.push_str(": ");
        head.push_str(value);
        head.push_str("\r\n");
    }
    head.push_str("\r\n");
    let mut response = head.into_bytes();
    response.extend_from_slice(body);
    response
}
