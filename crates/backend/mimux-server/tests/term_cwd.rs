#![cfg(test)]

//! Verifies plain-shell cwd frames through a real WebSocket and `/proc`.
//!
//! The server uses a temporary `HOME` and no live multiplexer session.

use std::{
    fs,
    process::{Child, Command},
    time::Duration,
};

use futures_util::{SinkExt, StreamExt};
use tokio_tungstenite::tungstenite::Message;

mod support;

fn start_server_with_home(port: u16, home: &std::path::Path, xdg_state: &std::path::Path) -> Child {
    Command::new(env!("CARGO_BIN_EXE_mimux-server"))
        .args(["--port", &port.to_string(), "--interface", "127.0.0.1"])
        .current_dir(home)
        .env("HOME", home)
        .env("XDG_DATA_HOME", home.join("xdg-data"))
        .env("XDG_STATE_HOME", xdg_state)
        .spawn()
        .expect("spawn mimux-server")
}

#[tokio::test]
async fn plain_shell_pushes_a_cwd_label_frame_after_cd() {
    let home = tempfile::tempdir().unwrap();
    let xdg_state = tempfile::tempdir().unwrap();
    let sub = home.path().join("workbench-xyz");
    fs::create_dir(&sub).unwrap();
    // An empty `.zshrc` prevents zsh's first-run wizard from consuming test input.
    fs::write(home.path().join(".zshrc"), "").unwrap();

    let server = support::spawn_on_free_port(|port| {
        start_server_with_home(port, home.path(), xdg_state.path())
    });

    let url = format!("ws://127.0.0.1:{}/ws?term=adhoc-test", server.port());
    let (mut ws, _) = tokio_tungstenite::connect_async(&url)
        .await
        .expect("ws connect");

    ws.send(Message::binary(b"cd workbench-xyz\n".to_vec()))
        .await
        .unwrap();

    let mut saw_label = false;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(4);
    while tokio::time::Instant::now() < deadline {
        if let Ok(Some(Ok(Message::Text(t)))) =
            tokio::time::timeout(Duration::from_millis(500), ws.next()).await
            && t.contains(r#""type":"cwd""#)
            && t.contains("workbench-xyz")
        {
            saw_label = true;
            break;
        }
    }
    assert!(
        saw_label,
        "expected a cwd frame labelled with the subdir basename"
    );

    let _ = ws.close(None).await;
}
