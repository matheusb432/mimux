//! Uploads a 100 MiB synthetic file through the browser's upload dialog over a throttled uplink
//! whose connections drop mid-way, and reports the bytes the browser sent against the file's
//! size.

use std::{
    fs,
    net::SocketAddr,
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use anyhow::{Context as _, Result, ensure};
use mimux_benchmarks::custom_report;
use mimux_browser_benchmarks::{
    app::{self, ServerOptions},
    browser,
};
use mimux_ui_contracts::test_ids;
use playwright_rs::expect;
use serde::Serialize;
use tokio::{
    io::{AsyncReadExt as _, AsyncWriteExt as _},
    net::{TcpListener, TcpSocket, TcpStream},
    sync::watch,
};

const FILE_NAME: &str = "synthetic-upload.bin";
const CHUNK_BYTES: u64 = 1024 * 1024;
const FILE_CHUNKS: u64 = 100;
const FILE_BYTES: u64 = CHUNK_BYTES * FILE_CHUNKS;
/// A weak phone uplink: 16 Mbit/s.
const UPLINK_BYTES_PER_SECOND: u64 = 2 * 1024 * 1024;
/// Percentages of the file sent when every connection drops, followed by an outage.
const DROPS_AT_PERCENT: [u64; 2] = [35, 70];
const OUTAGE: Duration = Duration::from_secs(5);
const UPLOAD_TIMEOUT: Duration = Duration::from_mins(10);
/// Keeps the bytes the proxy has not read yet small, so a drop loses what the browser
/// considered sent, as a dropped radio link does.
const PROXY_RECEIVE_BUFFER_BYTES: u32 = 64 * 1024;
const PROXY_READ_BYTES: usize = 16 * 1024;

#[derive(Serialize)]
struct Report {
    file_bytes: u64,
    uplink_bytes_per_second: u64,
    drops_at_percent: Vec<u64>,
    outage_seconds: u64,
    drops: Vec<DropRecord>,
    browser_sent_bytes: u64,
    sent_over_file_ratio: f64,
    /// What a single request that restarts from zero after each drop would send at least.
    restart_from_zero_bytes_min: u64,
    connections: u64,
    elapsed_seconds: f64,
    stored_path: String,
    stored_matches: bool,
    staged_files_left: usize,
}

#[derive(Serialize)]
struct DropRecord {
    at_sent_bytes: u64,
    at_seconds: f64,
}

#[tokio::main]
async fn main() -> Result<()> {
    let directory = custom_report::workspace_root()?.join(".artifacts/benchmarks/upload-resume");
    fs::create_dir_all(&directory)?;
    let home = tempfile::tempdir()?;
    let server = app::start(ServerOptions {
        log_path: Some(directory.join("server.log")),
        home: Some(home.path().to_owned()),
        ..ServerOptions::default()
    })
    .await?;
    let server_address: SocketAddr = server
        .origin()
        .trim_start_matches("http://")
        .parse()
        .context("parsing the server address")?;
    let uplink = Uplink::start(server_address)?;
    let session = browser::open_with(|options| {
        options.proxy(
            playwright_rs::protocol::ProxySettings::new(uplink.proxy_server())
                .bypass("<-loopback>"),
        )
    })
    .await?;
    let result = run(&session, &server, &uplink, home.path(), &directory).await;
    let _ = session
        .page
        .screenshot_to_file(&directory.join("final.png"), None)
        .await;
    let closed = session.close().await;
    let report = result?;
    closed?;
    let json = serde_json::to_string_pretty(&report)?;
    fs::write(directory.join("report.json"), &json)?;
    println!("{json}");
    ensure!(
        report.stored_matches,
        "the stored file differs from the sent file"
    );
    Ok(())
}

async fn run(
    session: &browser::Session,
    server: &app::ServerProcess,
    uplink: &Uplink,
    home: &Path,
    directory: &Path,
) -> Result<Report> {
    let page = &session.page;
    server.authorize(page).await?;
    page.goto(&server.url("/files"), None).await?;
    let upload_button = page.get_by_test_id(test_ids::FILES_UPLOAD_BUTTON.value());
    expect(upload_button.clone())
        .with_timeout(Duration::from_secs(30))
        .to_be_enabled()
        .await?;
    upload_button.click(None).await?;
    page.locator("[aria-label='Upload to current folder']")
        .click(None)
        .await?;
    let size = page
        .evaluate_value(&select_synthetic_file_script())
        .await
        .context("selecting the synthetic file")?;
    ensure!(
        size == FILE_BYTES.to_string(),
        "the page built a {size}-byte file"
    );
    let confirm = page.get_by_test_id(test_ids::FILES_UPLOAD_CONFIRM.value());
    expect(confirm.clone()).to_be_visible().await?;
    uplink.reset();
    let started = Instant::now();
    confirm.click(None).await?;

    let stored = home.join(FILE_NAME);
    let mut drops = Vec::new();
    let mut pending_drops = DROPS_AT_PERCENT.iter().copied().peekable();
    loop {
        ensure!(
            started.elapsed() < UPLOAD_TIMEOUT,
            "the upload did not finish within {UPLOAD_TIMEOUT:?}"
        );
        let sent = uplink.sent_bytes();
        if let Some(&percent) = pending_drops.peek()
            && sent * 100 >= percent * FILE_BYTES
        {
            pending_drops.next();
            drops.push(DropRecord {
                at_sent_bytes: sent,
                at_seconds: started.elapsed().as_secs_f64(),
            });
            println!("dropping every connection at {sent} bytes sent");
            uplink.drop_connections(OUTAGE);
            let _ = page
                .screenshot_to_file(&directory.join(format!("drop-{}.png", drops.len())), None)
                .await;
        }
        if fs::metadata(&stored).is_ok_and(|metadata| metadata.len() == FILE_BYTES)
            && pending_drops.peek().is_none()
        {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let elapsed_seconds = started.elapsed().as_secs_f64();
    expect(confirm)
        .with_timeout(Duration::from_secs(30))
        .to_be_hidden()
        .await?;
    let browser_sent_bytes = uplink.sent_bytes();
    // A single request fails with each drop, so each retry sends the file from its start.
    let restart_from_zero_bytes_min =
        drops.last().map_or(0, |drop| drop.at_sent_bytes) + FILE_BYTES;
    Ok(Report {
        file_bytes: FILE_BYTES,
        uplink_bytes_per_second: UPLINK_BYTES_PER_SECOND,
        drops_at_percent: DROPS_AT_PERCENT.to_vec(),
        outage_seconds: OUTAGE.as_secs(),
        drops,
        browser_sent_bytes,
        sent_over_file_ratio: ratio(browser_sent_bytes, FILE_BYTES),
        restart_from_zero_bytes_min,
        connections: uplink.connections(),
        elapsed_seconds,
        stored_path: stored.display().to_string(),
        stored_matches: fs::read(&stored)? == synthetic_file(),
        staged_files_left: staged_files(server),
    })
}

fn staged_files(server: &app::ServerProcess) -> usize {
    let staging = server.data_home().join("mimux/uploads");
    fs::read_dir(staging).map_or(0, Iterator::count)
}

#[expect(
    clippy::cast_precision_loss,
    reason = "byte counts in this report stay far below 2^52"
)]
fn ratio(numerator: u64, denominator: u64) -> f64 {
    numerator as f64 / denominator as f64
}

/// Builds the file in the page from distinct 1 MiB chunks, each starting with its index, so a
/// chunk stored twice or out of place shows, and selects it in the upload dialog's file input.
fn select_synthetic_file_script() -> String {
    format!(
        r#"(() => {{
            const chunkBytes = {CHUNK_BYTES};
            const base = new Uint8Array(chunkBytes);
            for (let index = 0; index < chunkBytes; index += 1) base[index] = (index * 7) % 251;
            const parts = [];
            for (let chunk = 0; chunk < {FILE_CHUNKS}; chunk += 1) {{
                const header = new Uint8Array(8);
                new DataView(header.buffer).setUint32(0, chunk);
                parts.push(header, base.subarray(8));
            }}
            const file = new File(parts, "{FILE_NAME}", {{ type: "application/octet-stream" }});
            const input = document.querySelector('[data-testid="{input}"]');
            const transfer = new DataTransfer();
            transfer.items.add(file);
            input.files = transfer.files;
            input.dispatchEvent(new Event("change", {{ bubbles: true }}));
            return String(file.size);
        }})()"#,
        input = test_ids::FILES_UPLOAD_INPUT.value(),
    )
}

fn synthetic_file() -> Vec<u8> {
    let chunk_bytes = usize::try_from(CHUNK_BYTES).unwrap_or(usize::MAX);
    let base = (0..chunk_bytes)
        .map(|index| u8::try_from(index * 7 % 251).unwrap_or_default())
        .collect::<Vec<_>>();
    let mut file = Vec::with_capacity(usize::try_from(FILE_BYTES).unwrap_or_default());
    for chunk in 0..u32::try_from(FILE_CHUNKS).unwrap_or_default() {
        file.extend_from_slice(&chunk.to_be_bytes());
        file.extend_from_slice(&[0; 4]);
        file.extend_from_slice(&base[8..]);
    }
    file
}

/// A SOCKS proxy in front of the server that paces what the browser sends, counts it, and can
/// drop every connection and refuse new ones for an outage. It connects every request to the
/// server, so the page keeps the server's own origin.
struct Uplink {
    port: u16,
    shared: Arc<UplinkShared>,
    accept: tokio::task::JoinHandle<()>,
}

struct UplinkShared {
    upstream: SocketAddr,
    sent_bytes: AtomicU64,
    connections: AtomicU64,
    next_send_at: parking_lot::Mutex<tokio::time::Instant>,
    outage_until: parking_lot::Mutex<Option<Instant>>,
    drops: watch::Sender<u64>,
}

impl Uplink {
    fn start(upstream: SocketAddr) -> Result<Self> {
        let socket = TcpSocket::new_v4()?;
        socket.set_recv_buffer_size(PROXY_RECEIVE_BUFFER_BYTES)?;
        socket.bind("127.0.0.1:0".parse()?)?;
        let listener = socket.listen(64)?;
        let port = listener.local_addr()?.port();
        let shared = Arc::new(UplinkShared {
            upstream,
            sent_bytes: AtomicU64::new(0),
            connections: AtomicU64::new(0),
            next_send_at: parking_lot::Mutex::new(tokio::time::Instant::now()),
            outage_until: parking_lot::Mutex::new(None),
            drops: watch::Sender::new(0),
        });
        let accept = tokio::spawn(accept_connections(listener, Arc::clone(&shared)));
        Ok(Self {
            port,
            shared,
            accept,
        })
    }

    /// The SOCKS proxy the browser sends every request through, loopback included.
    fn proxy_server(&self) -> String {
        format!("socks5://127.0.0.1:{}", self.port)
    }

    fn reset(&self) {
        self.shared.sent_bytes.store(0, Ordering::SeqCst);
        self.shared.connections.store(0, Ordering::SeqCst);
    }

    fn sent_bytes(&self) -> u64 {
        self.shared.sent_bytes.load(Ordering::SeqCst)
    }

    fn connections(&self) -> u64 {
        self.shared.connections.load(Ordering::SeqCst)
    }

    fn drop_connections(&self, outage: Duration) {
        *self.shared.outage_until.lock() = Some(Instant::now() + outage);
        self.shared.drops.send_modify(|drops| *drops += 1);
    }
}

impl Drop for Uplink {
    fn drop(&mut self) {
        self.accept.abort();
    }
}

async fn accept_connections(listener: TcpListener, shared: Arc<UplinkShared>) {
    while let Ok((client, _)) = listener.accept().await {
        let in_outage = shared
            .outage_until
            .lock()
            .is_some_and(|until| Instant::now() < until);
        if in_outage {
            drop(client);
            continue;
        }
        shared.connections.fetch_add(1, Ordering::SeqCst);
        tokio::spawn(relay(client, Arc::clone(&shared)));
    }
}

async fn relay(mut client: TcpStream, shared: Arc<UplinkShared>) {
    let mut drops = shared.drops.subscribe();
    if accept_socks_connect(&mut client).await.is_err() {
        return;
    }
    let Ok(upstream) = TcpStream::connect(shared.upstream).await else {
        return;
    };
    if client
        .write_all(&[5, 0, 0, 1, 0, 0, 0, 0, 0, 0])
        .await
        .is_err()
    {
        return;
    }
    let (mut client_read, mut client_write) = client.into_split();
    let (mut upstream_read, mut upstream_write) = upstream.into_split();
    let send = async {
        let mut buffer = vec![0; PROXY_READ_BYTES];
        while let Ok(read) = client_read.read(&mut buffer).await {
            if read == 0 {
                let _ = upstream_write.shutdown().await;
                break;
            }
            let read_bytes = u64::try_from(read).unwrap_or(u64::MAX);
            shared.sent_bytes.fetch_add(read_bytes, Ordering::SeqCst);
            let send_at = {
                let mut next = shared.next_send_at.lock();
                let start = (*next).max(tokio::time::Instant::now());
                *next = start
                    + Duration::from_nanos(read_bytes * 1_000_000_000 / UPLINK_BYTES_PER_SECOND);
                *next
            };
            tokio::time::sleep_until(send_at).await;
            if upstream_write.write_all(&buffer[..read]).await.is_err() {
                break;
            }
        }
    };
    let receive = tokio::io::copy(&mut upstream_read, &mut client_write);
    tokio::select! {
        _ = drops.changed() => {}
        _ = async { tokio::join!(send, receive) } => {}
    }
}

/// Reads a SOCKS5 greeting and CONNECT request without authentication, ignoring the requested
/// address since every connection goes to the server.
async fn accept_socks_connect(client: &mut TcpStream) -> std::io::Result<()> {
    let mut header = [0; 2];
    client.read_exact(&mut header).await?;
    let mut methods = vec![0; usize::from(header[1])];
    client.read_exact(&mut methods).await?;
    client.write_all(&[5, 0]).await?;
    let mut request = [0; 4];
    client.read_exact(&mut request).await?;
    let address_bytes = match request[3] {
        1 => 4,
        4 => 16,
        _ => usize::from(client.read_u8().await?),
    };
    let mut address_and_port = vec![0; address_bytes + 2];
    client.read_exact(&mut address_and_port).await.map(drop)
}
