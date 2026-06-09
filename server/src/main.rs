//! sapp-serve — Phase 0 PTY web bridge (replaces the 32-bit ttyd that
//! heap-crashes on Windows; see docs/ADR/0001-ttyd-unusable-on-native-windows.md).
//!
//! Serves the embedded Leptos CSR app (`client/dist`) on loopback and, per
//! WebSocket connection, spawns the psmux picker through ConPTY (via
//! portable-pty) and bridges
//! pty <-> ws. Wire protocol (we own both ends):
//!   client -> server : Binary = raw keystroke bytes; Text = JSON {type,cols,rows}
//!   server -> client : Binary = raw pty output bytes

use std::io::{Read, Write};
use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;
use std::sync::Arc;

use axum::{
    extract::{
        ws::{Message, WebSocket, WebSocketUpgrade},
        State,
    },
    http::{header, StatusCode, Uri},
    response::{IntoResponse, Response},
    routing::get,
    Router,
};
use clap::Parser;
use futures_util::{SinkExt, StreamExt};
use portable_pty::{native_pty_system, CommandBuilder, PtySize};
use rust_embed::RustEmbed;

use sapp_serve::{
    build_child, is_loopback, mode_label, parse_resize, ChildSpec,
    adapter::{claude::ClaudeAdapter, Adapter},
    event::{ClientMsg, Event, Mode},
    hub::SessionHub,
    input::{answer_keystrokes, intent_bytes, send_keystrokes},
    sessions::rich_sessions_from_filenames,
    tail::LineBuffer,
};
use axum::extract::Query;
use std::collections::HashMap as StdHashMap;

#[derive(RustEmbed)]
#[folder = "../client/dist"]
struct Asset;

#[derive(Parser, Debug)]
#[command(about = "Phase 0 PTY web bridge for mimux")]
struct Args {
    /// Port (default: $SAPP_PORT, then legacy $TTYD_LOCAL_PORT, then 7681).
    #[arg(long)]
    port: Option<u16>,
    /// Interface to bind. MUST be loopback in Phase 0 (no tunnel).
    #[arg(long, default_value = "127.0.0.1")]
    interface: IpAddr,
    /// Mirror mode: attach-or-create this one psmux session instead of the picker.
    #[arg(long)]
    attach: Option<String>,
    /// Multiplex mode: the picker script to run per connection.
    #[arg(long, default_value = "scripts/psmux-pick.ps1")]
    pick: String,
    /// psmux config passed in mirror mode.
    #[arg(long, default_value = "config/psmux.conf")]
    conf: String,
    /// psmux executable (mirror mode).
    #[arg(long, default_value = "psmux")]
    psmux: String,
}

struct AppState {
    spec: ChildSpec,
    cwd: PathBuf,
    sessions_dir: PathBuf,
    psmux: String,
    conf: String,
}

fn resolve_port(arg: Option<u16>) -> u16 {
    arg.or_else(|| std::env::var("SAPP_PORT").ok().and_then(|s| s.parse().ok()))
        .or_else(|| {
            std::env::var("TTYD_LOCAL_PORT")
                .ok()
                .and_then(|s| s.parse().ok())
        })
        .unwrap_or(7681)
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let args = Args::parse();

    // Phase 0 security boundary: loopback only. Refuse anything else, loudly.
    if !is_loopback(args.interface) {
        eprintln!(
            "sapp-serve: refusing to bind non-loopback interface {} (Phase 0 has no tunnel)",
            args.interface
        );
        std::process::exit(2);
    }

    let port = resolve_port(args.port);
    let spec = build_child(args.attach.as_deref(), &args.pick, &args.conf, &args.psmux);
    let cwd = std::env::current_dir()?;
    let state = Arc::new(AppState {
        spec,
        sessions_dir: cwd.join(".run").join("sessions"),
        cwd,
        psmux: args.psmux.clone(),
        conf: args.conf.clone(),
    });

    let app = Router::new()
        .route("/ws", get(ws_handler))
        .route("/sessions", get(sessions_handler))
        .fallback(static_handler)
        .with_state(state);

    let addr = SocketAddr::new(args.interface, port);
    // Bind FIRST and propagate failure: a dead/duplicate port must exit non-zero,
    // never print success on a port we don't actually own (the old ttyd bug).
    let listener = tokio::net::TcpListener::bind(addr).await.map_err(|e| {
        eprintln!("sapp-serve: failed to bind {addr}: {e}");
        e
    })?;
    println!(
        "sapp-serve up: http://{addr}  ({})",
        mode_label(args.attach.as_deref())
    );
    axum::serve(listener, app).await?;
    Ok(())
}

async fn static_handler(uri: Uri) -> Response {
    let raw = uri.path().trim_start_matches('/');
    let path = if raw.is_empty() { "index.html" } else { raw };
    match Asset::get(path) {
        Some(content) => {
            let mime = mime_guess::from_path(path).first_or_octet_stream();
            (
                [(header::CONTENT_TYPE, mime.as_ref())],
                content.data.into_owned(),
            )
                .into_response()
        }
        None => (StatusCode::NOT_FOUND, "not found").into_response(),
    }
}

/// GET /sessions — list the rich sessions discovered under `.run/sessions/`.
async fn sessions_handler(State(state): State<Arc<AppState>>) -> Response {
    let mut names: Vec<String> = match std::fs::read_dir(&state.sessions_dir) {
        Ok(rd) => rd
            .filter_map(|e| e.ok())
            .filter_map(|e| e.file_name().into_string().ok())
            .collect(),
        Err(_) => Vec::new(), // dir may not exist yet — empty list, not an error
    };
    names.sort();
    let list = rich_sessions_from_filenames(&names);
    axum::Json(list).into_response()
}

async fn ws_handler(
    ws: WebSocketUpgrade,
    Query(q): Query<StdHashMap<String, String>>,
    State(state): State<Arc<AppState>>,
) -> Response {
    // Rich mode iff ?session=<name> selects an existing .run/sessions/<name>.ndjson.
    if let Some(name) = q.get("session").cloned() {
        let ndjson = state.sessions_dir.join(format!("{name}.ndjson"));
        if ndjson.is_file() {
            let st = state.clone();
            return ws.on_upgrade(move |socket| handle_rich(socket, name, ndjson, st));
        }
    }
    // Fallback: the existing terminal/pty bridge, unchanged.
    ws.on_upgrade(move |socket| handle_socket(socket, state))
}

/// A pty attached to the shared psmux session, used ONLY as an input sink in
/// rich mode: keystrokes go in; the pty's own output is drained and discarded
/// (the rendered feed comes from the ndjson overlay). Spawned lazily on the
/// first input message so output-only / resume connections never create a
/// psmux session.
struct AttachPty {
    input: std::sync::mpsc::Sender<Vec<u8>>,
    master: Box<dyn portable_pty::MasterPty + Send>,
    child: Box<dyn portable_pty::Child + Send + Sync>,
    write_handle: std::thread::JoinHandle<()>,
    drain_handle: std::thread::JoinHandle<()>,
}

fn spawn_attach_pty(state: &AppState, name: &str) -> anyhow::Result<AttachPty> {
    // `pick` is irrelevant in mirror/attach mode; pass "".
    let spec = build_child(Some(name), "", &state.conf, &state.psmux);
    let pair = native_pty_system().openpty(PtySize {
        rows: 30,
        cols: 120,
        pixel_width: 0,
        pixel_height: 0,
    })?;
    let mut cmd = CommandBuilder::new(&spec.program);
    for a in &spec.args {
        cmd.arg(a);
    }
    cmd.cwd(&state.cwd);
    let child = pair.slave.spawn_command(cmd)?;
    drop(pair.slave);

    let reader = pair.master.try_clone_reader()?;
    let writer = pair.master.take_writer()?;
    let master = pair.master;

    let (in_tx, in_rx) = std::sync::mpsc::channel::<Vec<u8>>();
    let write_handle = std::thread::spawn(move || {
        let mut writer = writer;
        while let Ok(d) = in_rx.recv() {
            if writer.write_all(&d).is_err() {
                break;
            }
            let _ = writer.flush();
        }
    });
    // Drain the pty output so the child never blocks on a full buffer; discard it.
    let drain_handle = std::thread::spawn(move || {
        let mut reader = reader;
        let mut buf = [0u8; 8192];
        loop {
            match reader.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(_) => {}
            }
        }
    });

    Ok(AttachPty { input: in_tx, master, child, write_handle, drain_handle })
}

/// Rich mode: tail the session's ndjson through the Claude adapter, stream the
/// resulting events as JSON Text frames, and answer `resume`. Input/keystrokes
/// (`Send`/`Intent`/`Answer`/`Resize`/raw `Binary`) are injected into the shared
/// session via a lazily-spawned attach-pty (see `AttachPty`/`ensure_attach`).
async fn handle_rich(socket: WebSocket, name: String, ndjson: PathBuf, state: Arc<AppState>) {
    let hub = Arc::new(SessionHub::new(2048));

    // Subscribe BEFORE the first push so the broadcast buffer holds the session
    // event and every line; the writer's recv loop then delivers them in order,
    // exactly once — no replay seed needed. (Anti pre-subscription race.)
    let mut rx = hub.subscribe();

    // Announce the session first (seq=1, replayable).
    hub.push(Event::Session {
        name: name.clone(),
        cwd: ndjson.parent().and_then(|p| p.to_str()).unwrap_or("").to_string(),
        agent: Some("claude".to_string()),
        mode: Mode::Rich,
    });

    // Tailer thread: follow the file, map each line, push to the hub.
    let tail_hub = hub.clone();
    let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let tail_stop = stop.clone();
    let tail_path = ndjson.clone();
    let tailer = std::thread::spawn(move || {
        use std::io::{Read, Seek, SeekFrom};
        let mut adapter = ClaudeAdapter::new();
        let mut lb = LineBuffer::new();
        let mut offset: u64 = 0;
        let mut buf = [0u8; 8192];
        while !tail_stop.load(std::sync::atomic::Ordering::Relaxed) {
            if let Ok(mut f) = std::fs::File::open(&tail_path) {
                let _ = f.seek(SeekFrom::Start(offset));
                loop {
                    match f.read(&mut buf) {
                        Ok(0) => break,
                        Ok(n) => {
                            offset += n as u64;
                            for line in lb.push(&buf[..n]) {
                                for ev in adapter.map(&line) {
                                    tail_hub.push(ev);
                                }
                            }
                        }
                        Err(_) => break,
                    }
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(150));
        }
    });

    let (mut ws_tx, mut ws_rx) = socket.split();

    // Writer: forward broadcast envelopes as Text frames. Because `rx` was
    // subscribed BEFORE the first push, the broadcast buffer already holds the
    // session event and any fast initial lines, so the recv loop alone delivers
    // them in order with no separate replay seed (which would double-send them).
    // `resume` answers flow through the same loop via `hub.resend`.
    let writer = tokio::spawn(async move {
        loop {
            match rx.recv().await {
                Ok(env) => {
                    let json = serde_json::to_string(&env).unwrap_or_default();
                    if ws_tx.send(Message::Text(json)).await.is_err() {
                        break;
                    }
                }
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                Err(_) => break,
            }
        }
        let _ = ws_tx.send(Message::Close(None)).await;
    });

    // Lazily-spawned input sink; None until the first input message arrives.
    let mut attach: Option<AttachPty> = None;

    while let Some(Ok(msg)) = ws_rx.next().await {
        match msg {
            Message::Text(t) => match serde_json::from_str::<ClientMsg>(&t) {
                Ok(ClientMsg::Resume { after }) => {
                    for env in hub.replay(after) {
                        hub.resend(env);
                    }
                }
                Ok(ClientMsg::Send { text }) => {
                    if let Some(a) = ensure_attach(&mut attach, &state, &name) {
                        let _ = a.input.send(send_keystrokes(&text));
                    }
                }
                Ok(ClientMsg::Intent { id }) => {
                    if let Some(bytes) = intent_bytes(&id) {
                        if let Some(a) = ensure_attach(&mut attach, &state, &name) {
                            let _ = a.input.send(bytes.to_vec());
                        }
                    }
                }
                Ok(ClientMsg::Answer { id: _, selected, text }) => {
                    if let Some(a) = ensure_attach(&mut attach, &state, &name) {
                        let _ = a.input.send(answer_keystrokes(&selected, text.as_deref()));
                    }
                }
                Ok(ClientMsg::Resize { cols, rows }) => {
                    if let Some(a) = ensure_attach(&mut attach, &state, &name) {
                        let _ = a.master.resize(PtySize {
                            rows,
                            cols,
                            pixel_width: 0,
                            pixel_height: 0,
                        });
                    }
                }
                Err(_) => {}
            },
            Message::Binary(d) => {
                if let Some(a) = ensure_attach(&mut attach, &state, &name) {
                    let _ = a.input.send(d);
                }
            }
            Message::Close(_) => break,
            _ => {}
        }
    }

    // Teardown: stop the tailer + writer, then the attach-pty if it was created.
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    writer.abort();
    let _ = tailer.join();
    if let Some(mut a) = attach {
        let _ = a.child.kill();
        drop(a.input); // ends the write thread
        let _ = a.write_handle.join();
        let _ = a.drain_handle.join();
    }
}

/// Lazily create the attach-pty on first use; returns a reference, or None if
/// the spawn fails (rich output still streams — input just won't work).
fn ensure_attach<'a>(
    slot: &'a mut Option<AttachPty>,
    state: &AppState,
    name: &str,
) -> Option<&'a AttachPty> {
    if slot.is_none() {
        match spawn_attach_pty(state, name) {
            Ok(a) => *slot = Some(a),
            Err(e) => eprintln!("sapp-serve: attach pty for '{name}' failed: {e}"),
        }
    }
    slot.as_ref()
}

/// Bridge one browser connection to a fresh pty child. Each connection is
/// independent (its own picker/session) — that is the multiplex model.
async fn handle_socket(socket: WebSocket, state: Arc<AppState>) {
    let pair = match native_pty_system().openpty(PtySize {
        rows: 30,
        cols: 120,
        pixel_width: 0,
        pixel_height: 0,
    }) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("sapp-serve: openpty failed: {e}");
            return;
        }
    };

    let mut cmd = CommandBuilder::new(&state.spec.program);
    for a in &state.spec.args {
        cmd.arg(a);
    }
    cmd.cwd(&state.cwd);

    let mut child = match pair.slave.spawn_command(cmd) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("sapp-serve: spawn '{}' failed: {e}", state.spec.program);
            return;
        }
    };
    drop(pair.slave); // so the conpty signals EOF when the child exits

    let reader = match pair.master.try_clone_reader() {
        Ok(r) => r,
        Err(e) => {
            eprintln!("sapp-serve: clone reader failed: {e}");
            let _ = child.kill();
            return;
        }
    };
    let writer = match pair.master.take_writer() {
        Ok(w) => w,
        Err(e) => {
            eprintln!("sapp-serve: take writer failed: {e}");
            let _ = child.kill();
            return;
        }
    };
    let master = pair.master;

    let (mut ws_tx, mut ws_rx) = socket.split();

    // pty output -> async channel -> ws (binary)
    let (out_tx, mut out_rx) = tokio::sync::mpsc::unbounded_channel::<Vec<u8>>();
    let read_handle = std::thread::spawn(move || {
        let mut reader = reader;
        let mut buf = [0u8; 8192];
        loop {
            match reader.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    if out_tx.send(buf[..n].to_vec()).is_err() {
                        break;
                    }
                }
            }
        }
    });

    let forward = tokio::spawn(async move {
        while let Some(b) = out_rx.recv().await {
            if ws_tx.send(Message::Binary(b)).await.is_err() {
                break;
            }
        }
        let _ = ws_tx.send(Message::Close(None)).await;
    });

    // ws input -> blocking write thread -> pty
    let (in_tx, in_rx) = std::sync::mpsc::channel::<Vec<u8>>();
    let write_handle = std::thread::spawn(move || {
        let mut writer = writer;
        while let Ok(d) = in_rx.recv() {
            if writer.write_all(&d).is_err() {
                break;
            }
            let _ = writer.flush();
        }
    });

    while let Some(Ok(msg)) = ws_rx.next().await {
        match msg {
            Message::Binary(d) => {
                if in_tx.send(d).is_err() {
                    break;
                }
            }
            Message::Text(t) => {
                if let Some((cols, rows)) = parse_resize(&t) {
                    let _ = master.resize(PtySize {
                        rows,
                        cols,
                        pixel_width: 0,
                        pixel_height: 0,
                    });
                }
            }
            Message::Close(_) => break,
            _ => {}
        }
    }

    // Teardown: kill child, end both threads, stop forwarding.
    let _ = child.kill();
    drop(in_tx);
    drop(master);
    forward.abort();
    let _ = read_handle.join();
    let _ = write_handle.join();
}
