//! End-to-end: a plain-shell terminal (`?term=<adhoc>`, no `&cwd`) opens in the
//! server's HOME and, as the shell `cd`s, the bridge pushes `{"type":"cwd"}`
//! label frames read from /proc. Hermetic — a tempdir HOME, no zellij.

use std::{
    fs,
    process::{Child, Command},
    time::Duration,
};

use futures_util::{SinkExt, StreamExt};
use tokio_tungstenite::tungstenite::Message;

mod support;

fn start_server_with_home(port: u16, home: &std::path::Path, xdg_state: &std::path::Path) -> Child {
    Command::new(env!("CARGO_BIN_EXE_sapp-serve"))
        .args(["--port", &port.to_string(), "--interface", "127.0.0.1"])
        .current_dir(home)
        .env("HOME", home)
        .env("XDG_STATE_HOME", xdg_state)
        .spawn()
        .expect("spawn sapp-serve")
}

#[tokio::test]
async fn plain_shell_pushes_a_cwd_label_frame_after_cd() {
    let home = tempfile::tempdir().unwrap();
    let xdg_state = tempfile::tempdir().unwrap();
    let sub = home.path().join("workbench-xyz");
    fs::create_dir(&sub).unwrap();
    // A dotfile-less HOME makes zsh's interactive newuser-install wizard eat
    // the first keystrokes instead of running them as commands; an empty
    // rcfile keeps this hermetic without depending on the test runner's own.
    fs::write(home.path().join(".zshrc"), "").unwrap();

    let server = support::spawn_on_free_port(|port| {
        start_server_with_home(port, home.path(), xdg_state.path())
    });

    let url = format!("ws://127.0.0.1:{}/ws?term=adhoc-test", server.port());
    let (mut ws, _) = tokio_tungstenite::connect_async(&url)
        .await
        .expect("ws connect");

    // Drive the shell into the subdir; its prompt redraw is when /proc updates.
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
