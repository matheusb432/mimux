//! End-to-end: a tracked record whose `transcript_path` points at a static
//! fixture streams as JSON Text frames over /ws?session=<name>, and `resume`
//! replays the tail. This exercises main.rs's rich path without a live agent
//! or zellij.

use std::{
    fs,
    process::{Child, Command},
    time::Duration,
};

use futures_util::{SinkExt, StreamExt};
use tokio_tungstenite::tungstenite::Message;

mod support;

/// Start sapp-serve with an isolated tracked-agents store so the real
/// machine's `.local/state/sapp-phone-app/agents.json` is never touched.
fn start_server_with_state(port: u16, cwd: &std::path::Path, xdg_state: &std::path::Path) -> Child {
    Command::new(env!("CARGO_BIN_EXE_sapp-serve"))
        .args(["--port", &port.to_string(), "--interface", "127.0.0.1"])
        .current_dir(cwd)
        .env("XDG_STATE_HOME", xdg_state)
        .spawn()
        .expect("spawn sapp-serve")
}

/// Connect to `url`, collect the first Text frame (if any) and whether the
/// socket closed promptly — the shape a `close_with_reason` call produces.
async fn connect_and_await_reason(url: &str) -> (Option<String>, bool) {
    let (mut ws, _) = tokio_tungstenite::connect_async(url)
        .await
        .expect("ws connect");
    let mut reason = None;
    let mut closed = false;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
    while tokio::time::Instant::now() < deadline {
        match tokio::time::timeout(Duration::from_millis(500), ws.next()).await {
            Ok(Some(Ok(Message::Text(t)))) => reason = Some(t.to_string()),
            Ok(Some(Ok(Message::Close(_))) | None) | Err(_) => {
                closed = true;
                break;
            }
            _ => {}
        }
    }
    (reason, closed)
}

/// A session tracked via hooks whose record carries no transcript must close
/// with an explicit reason on `?session=` connect, never fall through to the
/// unrelated legacy PTY bridge protocol.
#[tokio::test]
async fn tracked_only_session_closes_with_explicit_reason() {
    let cwd = tempfile::tempdir().unwrap();
    let xdg_state = tempfile::tempdir().unwrap();
    let store_path = xdg_state.path().join("sapp-phone-app").join("agents.json");
    fs::create_dir_all(store_path.parent().unwrap()).unwrap();
    fs::write(
        &store_path,
        r#"{"version":1,"sessions":{"cfg":{"agent":"claude","cwd":"/repo","started_at":"2026-07-01T09:00:00Z","last_seen":"2026-07-01T09:10:00Z","turn_count":3,"status":"running","ended_at":null}}}"#,
    )
    .unwrap();

    let server = support::spawn_on_free_port(|port| {
        start_server_with_state(port, cwd.path(), xdg_state.path())
    });

    let url = format!("ws://127.0.0.1:{}/ws?session=cfg", server.port());
    let (reason, closed) = connect_and_await_reason(&url).await;
    assert!(
        reason
            .as_deref()
            .is_some_and(|r| r.contains("no transcript")),
        "expected a 'no transcript' reason frame, got {reason:?}"
    );
    assert!(
        closed,
        "expected the socket to close promptly after the reason frame"
    );
}

/// A session tracked via hooks whose record carries a `transcript_path`
/// (Claude's native `.jsonl`) must replay the full transcript as rich frames
/// from that file and answer `resume` — transcripts come from the hooks' own
/// payload, the server's sole rich source.
#[tokio::test]
async fn native_transcript_session_streams_rich_frames_and_resumes() {
    let cwd = tempfile::tempdir().unwrap();
    let xdg_state = tempfile::tempdir().unwrap();

    // The native transcript lives where Claude writes it in real life
    // (~/.claude/projects/<slug>/<session-id>.jsonl).
    let claude_projects = tempfile::tempdir().unwrap();
    let transcript = claude_projects.path().join("abc-123.jsonl");
    let fixture = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/claude/turn-bash-edit.ndjson"
    );
    fs::copy(fixture, &transcript).unwrap();

    let store_path = xdg_state.path().join("sapp-phone-app").join("agents.json");
    fs::create_dir_all(store_path.parent().unwrap()).unwrap();
    fs::write(
        &store_path,
        format!(
            r#"{{"version":1,"sessions":{{"cfg":{{"agent":"claude","cwd":"/repo","started_at":"2026-07-01T09:00:00Z","last_seen":"2026-07-01T09:10:00Z","turn_count":3,"status":"running","ended_at":null,"session_id":"abc-123","transcript_path":{}}}}}}}"#,
            serde_json::to_string(&transcript).unwrap()
        ),
    )
    .unwrap();

    let server = support::spawn_on_free_port(|port| {
        start_server_with_state(port, cwd.path(), xdg_state.path())
    });

    let url = format!("ws://127.0.0.1:{}/ws?session=cfg", server.port());
    let (mut ws, _) = tokio_tungstenite::connect_async(&url)
        .await
        .expect("ws connect");

    let mut texts: Vec<String> = Vec::new();
    let deadline = tokio::time::Instant::now() + Duration::from_millis(1500);
    while tokio::time::Instant::now() < deadline {
        match tokio::time::timeout(Duration::from_millis(300), ws.next()).await {
            Ok(Some(Ok(Message::Text(t)))) => texts.push(t.to_string()),
            Ok(Some(Ok(_))) => {}
            _ => break,
        }
        if texts.len() >= 14 {
            break;
        }
    }

    assert!(
        texts.len() >= 14,
        "expected the full fixture replay, got {} frames: {:#?}",
        texts.len(),
        texts
    );
    assert!(
        texts[0].contains("\"ev\":\"session\""),
        "first: {}",
        texts[0]
    );
    assert!(texts.iter().any(|t| t.contains("\"ev\":\"prompt\"")));
    assert!(texts.iter().any(|t| t.contains("\"ev\":\"diff\"")));
    assert!(texts.iter().any(|t| t.contains("\"ev\":\"turn_end\"")));

    // Resume from seq 0 replays everything retained.
    ws.send(Message::text(r#"{"type":"resume","after":0}"#))
        .await
        .unwrap();
    let mut replayed = 0;
    let rdeadline = tokio::time::Instant::now() + Duration::from_millis(800);
    while tokio::time::Instant::now() < rdeadline {
        match tokio::time::timeout(Duration::from_millis(300), ws.next()).await {
            Ok(Some(Ok(Message::Text(_)))) => replayed += 1,
            _ => break,
        }
        if replayed >= 14 {
            break;
        }
    }
    assert!(replayed >= 14, "resume replayed only {replayed} frames");

    let _ = ws.close(None).await;
}

/// An idle rich session receives an app-level `{"type":"heartbeat"}` control
/// frame after the heartbeat period — the sole liveness signal now that there
/// is no WS ping. `#[ignore]`d because it must outwait `HEARTBEAT_PERIOD_MS`
/// (~20s), too slow for the default suite; run with `--ignored`.
#[tokio::test]
#[ignore = "waits out the ~20s heartbeat period; run with --ignored"]
async fn idle_rich_session_receives_heartbeat_frame() {
    let cwd = tempfile::tempdir().unwrap();
    let xdg_state = tempfile::tempdir().unwrap();
    let claude_projects = tempfile::tempdir().unwrap();
    let transcript = claude_projects.path().join("abc-123.jsonl");
    let fixture = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/claude/turn-bash-edit.ndjson"
    );
    fs::copy(fixture, &transcript).unwrap();

    let store_path = xdg_state.path().join("sapp-phone-app").join("agents.json");
    fs::create_dir_all(store_path.parent().unwrap()).unwrap();
    fs::write(
        &store_path,
        format!(
            r#"{{"version":1,"sessions":{{"cfg":{{"agent":"claude","cwd":"/repo","started_at":"2026-07-01T09:00:00Z","last_seen":"2026-07-01T09:10:00Z","turn_count":3,"status":"running","ended_at":null,"session_id":"abc-123","transcript_path":{}}}}}}}"#,
            serde_json::to_string(&transcript).unwrap()
        ),
    )
    .unwrap();

    let server = support::spawn_on_free_port(|port| {
        start_server_with_state(port, cwd.path(), xdg_state.path())
    });

    let url = format!("ws://127.0.0.1:{}/ws?session=cfg", server.port());
    let (mut ws, _) = tokio_tungstenite::connect_async(&url)
        .await
        .expect("ws connect");

    // Drain the initial replay, then wait past the heartbeat period for a
    // `{"type":"heartbeat"}` control frame among the (otherwise idle) stream.
    let mut saw_heartbeat = false;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(25);
    while tokio::time::Instant::now() < deadline {
        if let Ok(Some(Ok(Message::Text(t)))) =
            tokio::time::timeout(Duration::from_secs(2), ws.next()).await
            && t.contains(r#""type":"heartbeat""#)
        {
            saw_heartbeat = true;
            break;
        }
    }
    let _ = ws.close(None).await;
    assert!(
        saw_heartbeat,
        "idle rich session never emitted a heartbeat frame within 25s"
    );
}

/// A `?session=<name>` with no tracked record and no transcript is simply
/// unknown — same requirement: an explicit reason, never the legacy bridge.
#[tokio::test]
async fn unknown_session_closes_with_explicit_reason() {
    let cwd = tempfile::tempdir().unwrap();
    let xdg_state = tempfile::tempdir().unwrap();

    let server = support::spawn_on_free_port(|port| {
        start_server_with_state(port, cwd.path(), xdg_state.path())
    });

    let url = format!("ws://127.0.0.1:{}/ws?session=ghost", server.port());
    let (reason, closed) = connect_and_await_reason(&url).await;
    assert!(
        reason
            .as_deref()
            .is_some_and(|r| r.contains("unknown session")),
        "expected an 'unknown session' reason frame, got {reason:?}"
    );
    assert!(
        closed,
        "expected the socket to close promptly after the reason frame"
    );
}
