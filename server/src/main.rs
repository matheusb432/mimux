//! sapp-serve — Phase 0 PTY web bridge (Linux-first since ADR-0004; it
//! originally replaced ttyd, see docs/ADR/0001-ttyd-unusable-on-native-windows.md).
//!
//! Serves the embedded Leptos CSR app (`client/dist`) on loopback and, per
//! WebSocket connection, spawns the zellij picker (`sapp-serve pick`) on a
//! native pty (via portable-pty) and bridges
//! pty <-> ws. Wire protocol (we own both ends):
//!   client -> server : Binary = raw keystroke bytes; Text = JSON {type,cols,rows}
//!   server -> client : Binary = raw pty output bytes

use std::{
    collections::HashMap as StdHashMap, io::Read, net::SocketAddr, path::PathBuf, sync::Arc,
};

use axum::{
    Router,
    extract::{
        Query, State,
        ws::{Message, WebSocket, WebSocketUpgrade},
    },
    http::{StatusCode, Uri, header},
    response::{IntoResponse, Response},
    routing::get,
};
use clap::Parser;
use futures_util::{SinkExt, StreamExt};
use rust_embed::RustEmbed;
use sapp_serve::{
    ChildSpec,
    adapter::{Adapter, claude::ClaudeAdapter},
    build_child,
    cli::{Cli, Cmd, ServeArgs},
    event::{ClientMsg, Event, Mode},
    hub::SessionHub,
    input::{answer_keystrokes, intent_bytes, send_keystrokes},
    is_loopback, mode_label, parse_resize,
    pty::PtyProcess,
    sessions::rich_sessions_from_filenames,
    tail::LineBuffer,
};

#[derive(RustEmbed)]
#[folder = "../client/dist"]
struct Asset;

struct AppState {
    spec: ChildSpec,
    cwd: PathBuf,
    sessions_dir: PathBuf,
    self_exe: String,
    zellij: String,
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let cli = Cli::parse();
    match cli.cmd {
        None => run_serve(cli.serve).await,
        Some(Cmd::Up(a)) => sapp_serve::ops::run_up(a),
        Some(Cmd::Down) => sapp_serve::ops::run_down(),
        Some(Cmd::Status { json }) => sapp_serve::ops::run_status(&cli.serve.zellij, json),
        Some(Cmd::Pick) => {
            sapp_serve::picker::run_pick(&cli.serve.zellij)?;
            Ok(())
        }
    }
}

async fn run_serve(args: ServeArgs) -> anyhow::Result<()> {
    // Phase 0 security boundary: loopback only. Refuse anything else, loudly.
    if !is_loopback(args.interface) {
        eprintln!(
            "sapp-serve: refusing to bind non-loopback interface {} (Phase 0 has no tunnel)",
            args.interface
        );
        std::process::exit(2);
    }

    let _ = dotenvy::dotenv();
    let port = sapp_serve::ops::resolve_port(args.port, |k| std::env::var(k).ok());
    let self_exe = std::env::current_exe()?.to_string_lossy().into_owned();
    let spec = build_child(args.attach.as_deref(), &self_exe, &args.zellij);
    let cwd = std::env::current_dir()?;
    let state = Arc::new(AppState {
        spec,
        sessions_dir: cwd.join(".run").join("sessions"),
        cwd,
        self_exe,
        zellij: args.zellij.clone(),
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

/// Spawn the input-sink pty for rich mode: a pty attached to the shared zellij
/// session whose keystrokes go in while its own output is drained and discarded
/// (the rendered feed comes from the ndjson overlay). Spawned lazily on the
/// first input message so output-only / resume connections never create a
/// zellij session.
fn spawn_attach_pty(state: &AppState, name: &str) -> anyhow::Result<PtyProcess> {
    let spec = build_child(Some(name), &state.self_exe, &state.zellij);
    let mut pty = PtyProcess::spawn(&spec, &state.cwd)?;
    // Drain the pty output so the child never blocks on a full buffer; discard it.
    if let Some(mut reader) = pty.take_reader() {
        std::thread::spawn(move || {
            let mut buf = [0u8; 8192];
            while matches!(reader.read(&mut buf), Ok(n) if n > 0) {}
        });
    }
    Ok(pty)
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
        cwd: ndjson
            .parent()
            .and_then(|p| p.to_str())
            .unwrap_or("")
            .to_string(),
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
    let mut attach: Option<PtyProcess> = None;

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
                        let _ = a.input().send(send_keystrokes(&text));
                    }
                }
                Ok(ClientMsg::Intent { id }) => {
                    if let Some(bytes) = intent_bytes(&id)
                        && let Some(a) = ensure_attach(&mut attach, &state, &name)
                    {
                        let _ = a.input().send(bytes.to_vec());
                    }
                }
                Ok(ClientMsg::Answer {
                    id: _,
                    selected,
                    text,
                }) => {
                    if let Some(a) = ensure_attach(&mut attach, &state, &name) {
                        let _ = a
                            .input()
                            .send(answer_keystrokes(&selected, text.as_deref()));
                    }
                }
                Ok(ClientMsg::Resize { cols, rows }) => {
                    if let Some(a) = ensure_attach(&mut attach, &state, &name) {
                        a.resize(cols, rows);
                    }
                }
                Err(_) => {}
            },
            Message::Binary(d) => {
                if let Some(a) = ensure_attach(&mut attach, &state, &name) {
                    let _ = a.input().send(d);
                }
            }
            Message::Close(_) => break,
            _ => {}
        }
    }

    // Teardown: stop the tailer + writer; the attach-pty (if any) cleans up on drop.
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    writer.abort();
    let _ = tailer.join();
    drop(attach);
}

/// Lazily create the attach-pty on first use; returns a reference, or None if
/// the spawn fails (rich output still streams — input just won't work).
fn ensure_attach<'a>(
    slot: &'a mut Option<PtyProcess>,
    state: &AppState,
    name: &str,
) -> Option<&'a PtyProcess> {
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
    let mut pty = match PtyProcess::spawn(&state.spec, &state.cwd) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("sapp-serve: spawn '{}' failed: {e}", state.spec.program);
            return;
        }
    };
    let reader = pty.take_reader().expect("reader taken once, on spawn");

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

    while let Some(Ok(msg)) = ws_rx.next().await {
        match msg {
            Message::Binary(d) => {
                if pty.input().send(d).is_err() {
                    break;
                }
            }
            Message::Text(t) => {
                if let Some((cols, rows)) = parse_resize(&t) {
                    pty.resize(cols, rows);
                }
            }
            Message::Close(_) => break,
            _ => {}
        }
    }

    // Teardown: kill child + end the write thread (pty drop), stop forwarding,
    // then join the output reader thread.
    drop(pty);
    forward.abort();
    let _ = read_handle.join();
}
