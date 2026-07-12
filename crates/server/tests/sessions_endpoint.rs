//! Integration: /sessions lists tracked-agent records (the transcript-path
//! probe decides rich vs terminal) and self-heals abrupt-kill sessions
//! against the live zellij list. Spawns the real sapp-serve binary against a
//! stub zellij and a tempdir `XDG_STATE_HOME`, so it never touches the real
//! machine's tracked-agents store.

use std::{
    fmt::Write as _,
    process::{Child, Command},
};

mod support;

/// A stub zellij whose `list-sessions -n` prints one session name per line;
/// any other subcommand is a silent no-op. Returns the owning `TempDir`
/// alongside the script path — the caller must keep it alive for the
/// script's lifetime; dropping it removes the directory.
fn stub_zellij_listing(sessions: &[&str]) -> (tempfile::TempDir, std::path::PathBuf) {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().expect("tempdir");
    let script = dir.path().join("zellij");
    let printed = sessions.iter().fold(String::new(), |mut out, session| {
        let _ = writeln!(out, "{session}");
        out
    });
    let body =
        format!("#!/bin/sh\ncase \"$1\" in\n  list-sessions) printf '%s' '{printed}' ;;\nesac\n");
    std::fs::write(&script, body).unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    (dir, script)
}

fn spawn_server(
    port: u16,
    cwd: &std::path::Path,
    zellij: &std::path::Path,
    xdg_state: &std::path::Path,
) -> Child {
    Command::new(env!("CARGO_BIN_EXE_sapp-serve"))
        .args([
            "--port",
            &port.to_string(),
            "--interface",
            "127.0.0.1",
            "--zellij",
        ])
        .arg(zellij)
        .current_dir(cwd)
        .env("XDG_STATE_HOME", xdg_state)
        .spawn()
        .expect("spawn sapp-serve")
}

#[test]
fn sessions_endpoint_surfaces_a_tracked_session_with_no_transcript() {
    let cwd = tempfile::tempdir().unwrap();
    let xdg_state = tempfile::tempdir().unwrap();
    let store_path = xdg_state.path().join("sapp-phone-app").join("agents.json");
    std::fs::create_dir_all(store_path.parent().unwrap()).unwrap();
    std::fs::write(
        &store_path,
        r#"{"version":1,"sessions":{"cfg":{"agent":"claude","cwd":"/home/u/projects/dotfiles","started_at":"2026-07-01T09:00:00Z","last_seen":"2026-07-01T09:10:00Z","turn_count":3,"status":"running","ended_at":null,"session_id":"abc-123","title":"fix-the-tests"}}}"#,
    )
    .unwrap();

    let (_zellij_dir, zellij) = stub_zellij_listing(&["cfg"]);
    let server = support::spawn_on_free_port(|port| {
        spawn_server(port, cwd.path(), &zellij, xdg_state.path())
    });

    let body = support::http_get(server.port(), "/sessions").2;
    let list: Vec<wire::SessionInfo> = serde_json::from_str(&body).unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].name, "cfg");
    assert_eq!(list[0].mode, wire::Mode::Terminal);
    assert_eq!(list[0].turn_count, Some(3));
    assert_eq!(list[0].status, Some(wire::AgentStatus::Running));
    assert_eq!(list[0].session_id.as_deref(), Some("abc-123"));
    assert_eq!(list[0].title.as_deref(), Some("fix-the-tests"));
}

#[test]
fn sessions_endpoint_lists_a_native_transcript_session_as_rich() {
    let cwd = tempfile::tempdir().unwrap();
    let xdg_state = tempfile::tempdir().unwrap();

    let claude_projects = tempfile::tempdir().unwrap();
    let transcript = claude_projects.path().join("abc-123.jsonl");
    std::fs::write(&transcript, "{}\n").unwrap(); // existence is what's probed

    let store_path = xdg_state.path().join("sapp-phone-app").join("agents.json");
    std::fs::create_dir_all(store_path.parent().unwrap()).unwrap();
    std::fs::write(
        &store_path,
        format!(
            r#"{{"version":1,"sessions":{{"cfg":{{"agent":"claude","cwd":"/repo","started_at":"2026-07-01T09:00:00Z","last_seen":"2026-07-01T09:10:00Z","turn_count":3,"status":"running","ended_at":null,"session_id":"abc-123","transcript_path":{}}}}}}}"#,
            serde_json::to_string(&transcript).unwrap()
        ),
    )
    .unwrap();

    let (_zellij_dir, zellij) = stub_zellij_listing(&["cfg"]);
    let server = support::spawn_on_free_port(|port| {
        spawn_server(port, cwd.path(), &zellij, xdg_state.path())
    });

    let body = support::http_get(server.port(), "/sessions").2;
    let list: Vec<wire::SessionInfo> = serde_json::from_str(&body).unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].name, "cfg");
    assert_eq!(list[0].mode, wire::Mode::Rich);
    assert_eq!(list[0].turn_count, Some(3));
}

#[test]
fn sessions_endpoint_reconciles_a_running_record_whose_zellij_session_is_gone() {
    let cwd = tempfile::tempdir().unwrap();
    let xdg_state = tempfile::tempdir().unwrap();
    let store_path = xdg_state.path().join("sapp-phone-app").join("agents.json");
    std::fs::create_dir_all(store_path.parent().unwrap()).unwrap();
    std::fs::write(
        &store_path,
        r#"{"version":1,"sessions":{"gone":{"agent":"claude","cwd":"/repo","started_at":"2026-07-01T09:00:00Z","last_seen":"2026-07-01T09:00:00Z","turn_count":1,"status":"running","ended_at":null}}}"#,
    )
    .unwrap();

    let (_zellij_dir, zellij) = stub_zellij_listing(&[]); // "gone" no longer live
    let server = support::spawn_on_free_port(|port| {
        spawn_server(port, cwd.path(), &zellij, xdg_state.path())
    });

    let body = support::http_get(server.port(), "/sessions").2;
    let list: Vec<wire::SessionInfo> = serde_json::from_str(&body).unwrap();
    assert_eq!(list[0].status, Some(wire::AgentStatus::Ended));

    // The reconciled state was written back, not just computed transiently.
    // Parsed rather than string-matched: `agents_store::save` pretty-prints
    // (`"status": "ended"`, space after the colon), so a compact-JSON
    // substring check would fail on formatting alone.
    let persisted: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&store_path).unwrap()).unwrap();
    assert_eq!(persisted["sessions"]["gone"]["status"], "ended");
}

#[test]
fn sessions_endpoint_prunes_an_ended_record_past_retention() {
    let cwd = tempfile::tempdir().unwrap();
    let xdg_state = tempfile::tempdir().unwrap();
    let store_path = xdg_state.path().join("sapp-phone-app").join("agents.json");
    std::fs::create_dir_all(store_path.parent().unwrap()).unwrap();
    std::fs::write(
        &store_path,
        r#"{"version":1,"sessions":{"old":{"agent":"claude","cwd":"/repo","started_at":"2026-01-01T00:00:00Z","last_seen":"2026-01-01T00:00:00Z","turn_count":1,"status":"ended","ended_at":"2026-01-01T00:00:00Z"},"cfg":{"agent":"claude","cwd":"/repo","started_at":"2026-07-01T09:00:00Z","last_seen":"2026-07-01T09:10:00Z","turn_count":3,"status":"running","ended_at":null}}}"#,
    )
    .unwrap();

    let (_zellij_dir, zellij) = stub_zellij_listing(&["cfg"]);
    let server = support::spawn_on_free_port(|port| {
        spawn_server(port, cwd.path(), &zellij, xdg_state.path())
    });

    let body = support::http_get(server.port(), "/sessions").2;
    let list: Vec<wire::SessionInfo> = serde_json::from_str(&body).unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].name, "cfg");

    // The prune was persisted, not just filtered from the response.
    let persisted: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&store_path).unwrap()).unwrap();
    assert!(persisted["sessions"].get("old").is_none());
    assert!(persisted["sessions"].get("cfg").is_some());
}
