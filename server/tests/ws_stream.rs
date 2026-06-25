//! End-to-end: a static fixture ndjson under .run/sessions/ streams as JSON
//! Text frames over /ws?session=demo, and `resume` replays the tail.
//! This exercises main.rs's rich path without a live agent or zellij.

use std::{
    fs,
    process::{Child, Command},
    time::Duration,
};

use futures_util::{SinkExt, StreamExt};
use tokio_tungstenite::tungstenite::Message;

/// Start sapp-serve in a temp cwd that contains .run/sessions/demo.ndjson.
fn start_server(port: u16, cwd: &std::path::Path) -> Child {
    Command::new(env!("CARGO_BIN_EXE_sapp-serve"))
        .args(["--port", &port.to_string(), "--interface", "127.0.0.1"])
        .current_dir(cwd)
        .spawn()
        .expect("spawn sapp-serve")
}

#[tokio::test]
async fn rich_session_streams_fixture_events_and_resumes() {
    // Arrange: temp cwd with the fixture copied to .run/sessions/demo.ndjson.
    let tmp = tempfile::tempdir().unwrap();
    let sdir = tmp.path().join(".run").join("sessions");
    fs::create_dir_all(&sdir).unwrap();
    let fixture = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/claude/turn-bash-edit.ndjson"
    );
    fs::copy(fixture, sdir.join("demo.ndjson")).unwrap();

    let port = 7699;
    let mut child = start_server(port, tmp.path());
    // Give it a moment to bind.
    tokio::time::sleep(Duration::from_millis(800)).await;

    // Act: connect and collect frames for a short window.
    let url = format!("ws://127.0.0.1:{port}/ws?session=demo");
    let (mut ws, _) = tokio_tungstenite::connect_async(&url)
        .await
        .expect("ws connect");

    let mut texts: Vec<String> = Vec::new();
    let deadline = tokio::time::Instant::now() + Duration::from_millis(1500);
    while tokio::time::Instant::now() < deadline {
        match tokio::time::timeout(Duration::from_millis(300), ws.next()).await {
            Ok(Some(Ok(Message::Text(t)))) => texts.push(t),
            Ok(Some(Ok(_))) => {}
            _ => break,
        }
        if texts.len() >= 14 {
            break;
        }
    }

    // Assert: session event first, then the 13 adapter events = 14 frames.
    assert!(
        texts.len() >= 14,
        "got {} frames: {:#?}",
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
    ws.send(Message::Text(r#"{"type":"resume","after":0}"#.into()))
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

    // Cleanup.
    let _ = ws.close(None).await;
    let _ = child.kill();
    let _ = child.wait();
}
