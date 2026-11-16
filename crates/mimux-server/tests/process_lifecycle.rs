#![cfg(test)]

//! Starts a server through the real process boundary on a data home that holds no database.

#![cfg(target_os = "linux")]

use std::process::Stdio;

use crate::support;

#[test]
fn startup_creates_and_migrates_a_missing_database_before_listening() {
    let root = tempfile::tempdir().unwrap();
    let database_path = mimux_infra::db::database_path_in(&root.path().join("xdg-data"));
    assert!(!database_path.exists());

    let _server = support::spawn_on_free_port(|port| {
        support::server_command(root.path(), &[])
            .args(["--port", &port.to_string(), "--interface", "127.0.0.1"])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap()
    });

    assert!(database_path.exists());
}
