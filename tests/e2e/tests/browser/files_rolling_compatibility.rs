//! Rolling compatibility between an installed Files client and the server protocol.

use std::{
    net::SocketAddr,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicU8, Ordering},
    },
};

use anyhow::Result;
use playwright_rs::{
    expect,
    protocol::{AriaRole, GetByRoleOptions},
};
use sapp_e2e::{dist_dir, handles, poll};

use crate::support::{Spec, get_button};

const MODE_V2: u8 = 0;
const MODE_V1_SHELL: u8 = 1;
const MODE_V1_WITH_RETAINED_SHELL: u8 = 2;
const LOAD_COUNT_KEY: &str = "sapp-files-rolling-test-load-count";

#[tokio::test]
async fn retained_v2_client_reloads_into_the_v1_server_shell() -> Result<()> {
    let Some(spec) = Spec::start("files_rolling_compatibility_reload").await? else {
        return Ok(());
    };
    let server = RollingServer::serve(dist_dir()).await?;
    let page = &spec.session.page;

    let outcome = async {
        spec.session
            .context
            .add_init_script(&load_counter_script())
            .await?;
        page.goto(&server.origin(), None).await?;
        wait_for_service_worker(page).await?;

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
        assert_eq!(load_count(page).await?, 2);
        Ok(())
    }
    .await;

    spec.finish(outcome).await
}

#[tokio::test]
async fn repeated_v1_mismatch_stops_reloading_and_offers_recovery() -> Result<()> {
    let Some(spec) = Spec::start("files_rolling_compatibility_recovery").await? else {
        return Ok(());
    };
    let server = RollingServer::serve(dist_dir()).await?;
    let page = &spec.session.page;

    let outcome = async {
        spec.session
            .context
            .add_init_script(&load_counter_script())
            .await?;
        page.goto(&server.origin(), None).await?;
        wait_for_service_worker(page).await?;

        server.set_mode(MODE_V1_WITH_RETAINED_SHELL);
        page.locator(handles::FILES_TAB_BUTTON).click(None).await?;
        poll::until("one compatibility reload", poll::TIMEOUT, || async {
            Ok(load_count(page).await? == 2)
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
        assert_eq!(load_count(page).await?, 2);
        Ok(())
    }
    .await;

    spec.finish(outcome).await
}

async fn wait_for_service_worker(page: &playwright_rs::protocol::Page) -> Result<()> {
    poll::until(
        "the service worker to control the rolling client",
        poll::TIMEOUT,
        || async {
            page.evaluate(
                "async () => {
                    await navigator.serviceWorker?.ready;
                    return navigator.serviceWorker?.controller != null;
                }",
                None::<&()>,
            )
            .await
            .map_err(Into::into)
        },
    )
    .await
}

fn load_counter_script() -> String {
    format!(
        "const key = '{LOAD_COUNT_KEY}';
         const count = Number(sessionStorage.getItem(key) ?? '0') + 1;
         sessionStorage.setItem(key, String(count));"
    )
}

async fn load_count(page: &playwright_rs::protocol::Page) -> Result<u64> {
    page.evaluate(
        &format!("() => Number(sessionStorage.getItem('{LOAD_COUNT_KEY}') ?? '0')"),
        None::<&()>,
    )
    .await
    .map_err(Into::into)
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
                &[("x-sapp-files-api-version", "2")],
            )
        } else {
            response(
                "404 Not Found",
                "text/plain; charset=utf-8",
                b"not found",
                &[],
            )
        }
    } else if path == "/tab-profiles" {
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
