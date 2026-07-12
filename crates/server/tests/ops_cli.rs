//! Behavior tests for the op-layer subcommands, run against the real binary.

use std::{
    net::TcpListener,
    process::{Command, Stdio},
    sync::{Mutex, MutexGuard},
};

static PORT_ALLOCATOR: Mutex<()> = Mutex::new(());

fn bin() -> Command {
    Command::new(env!("CARGO_BIN_EXE_sapp-serve"))
}

fn lock_port_allocator() -> MutexGuard<'static, ()> {
    PORT_ALLOCATOR
        .lock()
        .expect("port allocator mutex poisoned")
}

fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .expect("bind ephemeral port")
        .local_addr()
        .expect("read ephemeral port")
        .port()
}

#[test]
fn status_json_reports_no_listener_in_fresh_dir() {
    let _port_guard = lock_port_allocator();
    let dir = tempfile::tempdir().unwrap();
    let port = free_port(); // nothing listens on it
    let out = bin()
        .current_dir(dir.path())
        .env("SAPP_PORT", port.to_string())
        .args(["status", "--json"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["port"], port);
    assert_eq!(v["loopbackOnly"], false);
    assert!(v["pid"].is_null());
    assert!(v["sessions"].is_array());
}

#[test]
fn up_status_down_cycle() {
    use std::{
        net::TcpStream,
        time::{Duration, Instant},
    };

    let _port_guard = lock_port_allocator();
    let dir = tempfile::tempdir().unwrap();
    let port = free_port();
    let ps = port.to_string();

    // up: must exit 0, write the pidfile, and the server must accept connections.
    let out = bin()
        .current_dir(dir.path())
        .args(["up", "--port", &ps])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "up failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(dir.path().join(".run/serve.pid").is_file());
    assert!(TcpStream::connect(("127.0.0.1", port)).is_ok());

    // up again: refuses while running.
    let out2 = bin()
        .current_dir(dir.path())
        .args(["up", "--port", &ps])
        .output()
        .unwrap();
    assert!(!out2.status.success(), "second up must refuse");

    // status --json sees the live listener.
    let out = bin()
        .current_dir(dir.path())
        .env("SAPP_PORT", &ps)
        .args(["status", "--json"])
        .output()
        .unwrap();
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["loopbackOnly"], true, "status: {v}");
    assert!(v["pid"].is_number());

    // down: stops it and removes the pidfile.
    let out = bin().current_dir(dir.path()).arg("down").output().unwrap();
    assert!(
        out.status.success(),
        "down failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(!dir.path().join(".run/serve.pid").exists());
    let deadline = Instant::now() + Duration::from_secs(3);
    while TcpStream::connect(("127.0.0.1", port)).is_ok() {
        assert!(Instant::now() < deadline, "listener still up after down");
        std::thread::sleep(Duration::from_millis(100));
    }

    // down again: no pidfile is a friendly no-op.
    let out = bin().current_dir(dir.path()).arg("down").output().unwrap();
    assert!(out.status.success());
}

#[test]
fn pick_exits_cleanly_on_eof() {
    // stdin at EOF = a served connection closing; the picker must quit, not spin.
    let out = bin().arg("pick").stdin(Stdio::null()).output().unwrap();
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(String::from_utf8_lossy(&out.stdout).contains("zellij sessions"));
}
