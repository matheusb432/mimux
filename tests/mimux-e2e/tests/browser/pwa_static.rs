//! The installed PWA: the offline shell and the released server's response.
//!
//! The source-level PWA contract (manifest fields, icons, service-worker cache
//! split, safe-area rules) is asserted in `crates/frontend/mimux-client/tests`, where it runs
//! on every gate without a browser.

use std::{
    net::SocketAddr,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use anyhow::Result;
use mimux_e2e::{browser::Engine, dist_dir, handles, poll};
use playwright_rs::expect;

/// Content types the static server answers with, keyed by extension. The
/// service worker only caches responses it can classify, so a wrong type here
/// would silently break the offline shell.
const CONTENT_TYPES: &[(&str, &str)] = &[
    ("css", "text/css; charset=utf-8"),
    ("html", "text/html; charset=utf-8"),
    ("js", "text/javascript; charset=utf-8"),
    ("json", "application/json; charset=utf-8"),
    ("png", "image/png"),
    ("svg", "image/svg+xml; charset=utf-8"),
    ("wasm", "application/wasm"),
    ("webmanifest", "application/manifest+json; charset=utf-8"),
];

#[tokio::test]
async fn the_built_client_presents_the_launch_shell_before_mount() -> Result<()> {
    for required in ["index.html", "app-icon.svg"] {
        if !dist_dir().join(required).exists() {
            eprintln!("skipping PWA launch shell: dist/{required} missing");
            return Ok(());
        }
    }
    let Some(spec) = crate::support::Spec::start_without_app("pwa_launch_shell").await? else {
        return Ok(());
    };

    let outcome = async {
        let server = StaticServer::serve(dist_dir()).await?;
        let page = &spec.session.page;
        page.route("**/mimux-client-*.js", |route| async move {
            route.abort(None).await
        })
        .await?;
        page.goto(&server.origin(), None).await?;

        let splash = page.locator(handles::LAUNCH_SPLASH);
        expect(splash.clone()).to_be_visible().await?;
        expect(splash.locator("img"))
            .to_have_attribute("src", "/app-icon.svg")
            .await?;
        expect(splash).to_contain_text("Mimux").await?;
        Ok(())
    }
    .await;

    spec.finish(outcome).await
}

#[tokio::test]
async fn the_built_service_worker_serves_the_offline_shell() -> Result<()> {
    // Driving a navigation while offline crashes Playwright's WebKit build
    // with an internal error before the page is reached, so the offline path
    // is only verifiable on chromium. The service worker itself is engine
    // independent and its cache split is asserted in `crates/frontend/mimux-client/tests`.
    if Engine::from_env() == Engine::Webkit {
        eprintln!("skipping pwa_static offline shell: webkit cannot navigate offline");
        return Ok(());
    }
    for required in ["index.html", "sw.js", "manifest.webmanifest"] {
        if !dist_dir().join(required).exists() {
            eprintln!("skipping pwa_static offline shell: dist/{required} missing");
            return Ok(());
        }
    }
    let Some(spec) = crate::support::Spec::start_without_app("pwa_static_offline").await? else {
        return Ok(());
    };

    let outcome = async {
        let server = StaticServer::serve(dist_dir()).await?;
        let page = &spec.session.page;
        let service_worker_seen = Arc::new(AtomicBool::new(false));
        let service_worker_seen_for_event = Arc::clone(&service_worker_seen);
        spec.session
            .context
            .on_serviceworker(move |_| {
                service_worker_seen_for_event.store(true, Ordering::SeqCst);
                async { Ok(()) }
            })
            .await?;
        page.goto(&server.origin(), None).await?;

        poll::until(
            "the service worker to register and populate the shell cache",
            poll::TIMEOUT,
            || async { Ok(service_worker_seen.load(Ordering::SeqCst)) },
        )
        .await?;
        page.reload(None).await?;

        // With the network gone the shell must still mount from the cache.
        spec.session.context.set_offline(true).await?;
        page.goto(&server.origin(), None).await?;
        expect(page.locator(handles::APP_ROOT))
            .to_be_visible()
            .await?;
        expect(page.locator(handles::MANIFEST_LINK))
            .to_have_attribute("href", "/manifest.webmanifest")
            .await?;
        Ok(())
    }
    .await;

    spec.finish(outcome).await
}

/// A minimal static file server over the Trunk output, used to exercise the
/// service worker without the release binary's compression in the way.
struct StaticServer {
    address: SocketAddr,
    shutdown: Option<tokio::sync::oneshot::Sender<()>>,
}

impl StaticServer {
    async fn serve(root: PathBuf) -> Result<Self> {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let address = listener.local_addr()?;
        let (shutdown, mut stop) = tokio::sync::oneshot::channel();
        tokio::spawn(async move {
            loop {
                let accepted = tokio::select! {
                    result = listener.accept() => result,
                    _ = &mut stop => return,
                };
                let Ok((stream, _)) = accepted else { return };
                let root = root.clone();
                tokio::spawn(async move {
                    let _ = answer(stream, &root).await;
                });
            }
        });
        Ok(Self {
            address,
            shutdown: Some(shutdown),
        })
    }

    fn origin(&self) -> String {
        format!("http://{}", self.address)
    }
}

impl Drop for StaticServer {
    fn drop(&mut self) {
        if let Some(shutdown) = self.shutdown.take() {
            let _ = shutdown.send(());
        }
    }
}

async fn answer(mut stream: tokio::net::TcpStream, root: &Path) -> Result<()> {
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
    let relative = if path == "/" {
        "index.html"
    } else {
        &path[1..]
    };

    // Refuse anything that escapes the served root.
    let target = root.join(relative);
    let inside = target.starts_with(root) && !relative.contains("..");
    let body = if inside {
        tokio::fs::read(&target).await.ok()
    } else {
        None
    };

    let response = match body {
        Some(bytes) => {
            let extension = target
                .extension()
                .and_then(|value| value.to_str())
                .unwrap_or_default();
            let content_type = CONTENT_TYPES
                .iter()
                .find(|(known, _)| *known == extension)
                .map_or("application/octet-stream", |(_, value)| *value);
            let mut head = format!(
                "HTTP/1.1 200 OK\r\ncontent-type: {content_type}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                bytes.len()
            )
            .into_bytes();
            head.extend_from_slice(&bytes);
            head
        }
        None => b"HTTP/1.1 404 Not Found\r\ncontent-type: text/plain; charset=utf-8\r\ncontent-length: 9\r\nconnection: close\r\n\r\nnot found".to_vec(),
    };
    stream.write_all(&response).await?;
    stream.flush().await?;
    Ok(())
}
