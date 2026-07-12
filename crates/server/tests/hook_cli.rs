//! Spawned-binary contract for `sapp-serve hook` — the guarantees Claude
//! Code's hook wiring depends on: always exit 0, write only through the
//! resolved store, silent no-op without a session name or on garbage JSON.

use std::{
    io::Write as _,
    process::{Command, Stdio},
};

const START_BODY: &str = r#"{"cwd":"/tmp/repo-x","source":"startup","session_id":"abc-123","transcript_path":"/p/a.jsonl"}"#;

/// Run `sapp-serve hook <event>` with `body` on stdin. `session: None`
/// removes `ZELLIJ_SESSION_NAME` entirely (the silent no-op contract).
fn run_hook(
    event: &str,
    xdg_state: &std::path::Path,
    cwd: &std::path::Path,
    session: Option<&str>,
    body: &str,
) -> std::process::ExitStatus {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_sapp-serve"));
    cmd.args(["hook", event])
        .env("XDG_STATE_HOME", xdg_state)
        .env_remove("ZELLIJ_SESSION_NAME")
        .current_dir(cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if let Some(s) = session {
        cmd.env("ZELLIJ_SESSION_NAME", s);
    }
    let mut child = cmd.spawn().expect("spawn sapp-serve hook");
    let mut stdin = child.stdin.take().expect("piped stdin");
    stdin.write_all(body.as_bytes()).expect("write hook body");
    drop(stdin);
    child.wait().expect("wait for hook")
}

fn store_path(xdg_state: &std::path::Path) -> std::path::PathBuf {
    xdg_state.join("sapp-phone-app").join("agents.json")
}

fn agents_json(xdg_state: &std::path::Path) -> serde_json::Value {
    let raw = std::fs::read_to_string(store_path(xdg_state)).expect("agents.json written");
    serde_json::from_str(&raw).expect("agents.json is JSON")
}

#[test]
fn session_start_writes_a_running_record() {
    let xdg = tempfile::tempdir().unwrap();
    let cwd = tempfile::tempdir().unwrap();
    let status = run_hook(
        "session-start",
        xdg.path(),
        cwd.path(),
        Some("verifysess"),
        START_BODY,
    );
    assert!(status.success(), "hook must exit 0");
    let rec = &agents_json(xdg.path())["sessions"]["verifysess"];
    assert_eq!(rec["cwd"], "/tmp/repo-x");
    assert_eq!(rec["status"], "running");
    assert_eq!(rec["session_id"], "abc-123");
}

#[test]
fn malformed_json_exits_zero_and_writes_nothing() {
    let xdg = tempfile::tempdir().unwrap();
    let cwd = tempfile::tempdir().unwrap();
    let status = run_hook(
        "session-start",
        xdg.path(),
        cwd.path(),
        Some("s"),
        "{not json",
    );
    assert!(status.success(), "malformed payload must still exit 0");
    assert!(
        !store_path(xdg.path()).exists(),
        "garbage must write nothing"
    );
}

#[test]
fn missing_session_name_is_a_silent_noop() {
    let xdg = tempfile::tempdir().unwrap();
    let cwd = tempfile::tempdir().unwrap();
    let status = run_hook("session-start", xdg.path(), cwd.path(), None, START_BODY);
    assert!(status.success());
    assert!(!store_path(xdg.path()).exists());
}

#[test]
fn stop_bumps_turn_count() {
    let xdg = tempfile::tempdir().unwrap();
    let cwd = tempfile::tempdir().unwrap();
    run_hook(
        "session-start",
        xdg.path(),
        cwd.path(),
        Some("s"),
        START_BODY,
    );
    run_hook(
        "stop",
        xdg.path(),
        cwd.path(),
        Some("s"),
        r#"{"session_id":"abc-123"}"#,
    );
    assert_eq!(agents_json(xdg.path())["sessions"]["s"]["turn_count"], 1);
    run_hook(
        "stop",
        xdg.path(),
        cwd.path(),
        Some("s"),
        r#"{"session_id":"abc-123"}"#,
    );
    assert_eq!(agents_json(xdg.path())["sessions"]["s"]["turn_count"], 2);
}

#[test]
fn session_end_marks_the_record_ended() {
    let xdg = tempfile::tempdir().unwrap();
    let cwd = tempfile::tempdir().unwrap();
    run_hook(
        "session-start",
        xdg.path(),
        cwd.path(),
        Some("s"),
        START_BODY,
    );
    run_hook(
        "session-end",
        xdg.path(),
        cwd.path(),
        Some("s"),
        r#"{"session_id":"abc-123"}"#,
    );
    let rec = &agents_json(xdg.path())["sessions"]["s"];
    assert_eq!(rec["status"], "ended");
    assert!(!rec["ended_at"].is_null());
}

#[cfg(debug_assertions)]
#[test]
fn debug_default_writes_under_cwd_dev_state_when_xdg_unset() {
    // Spec §3: the debug binary's silent default is hermetic, rooted at cwd.
    // #[cfg(debug_assertions)] pins this to debug-build behavior; the HOME
    // override below is a second belt so a mis-profiled binary still can't
    // reach the real ~/.local/state.
    let cwd = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_sapp-serve"));
    cmd.args(["hook", "session-start"])
        .env_remove("XDG_STATE_HOME")
        .env("HOME", home.path())
        .env("ZELLIJ_SESSION_NAME", "s")
        .current_dir(cwd.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let mut child = cmd.spawn().expect("spawn hook");
    let mut stdin = child.stdin.take().unwrap();
    stdin.write_all(START_BODY.as_bytes()).unwrap();
    drop(stdin);
    assert!(child.wait().unwrap().success());
    let hermetic_store = cwd
        .path()
        .join(".run/dev-state/state/sapp-phone-app/agents.json");
    assert!(
        hermetic_store.exists(),
        "debug default must root at cwd/.run/dev-state"
    );
}
