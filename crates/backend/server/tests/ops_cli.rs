//! Runs operational CLI behavior tests against the compiled server binary.

use std::{
    net::TcpListener,
    path::Path,
    process::{Command, Stdio},
    sync::{Mutex, MutexGuard},
};

static PORT_ALLOCATOR: Mutex<()> = Mutex::new(());

fn bin_with_data_home(data_home: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_mimux-serve"));
    command.env("XDG_DATA_HOME", data_home);
    command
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

fn tmux_fixture() -> tempfile::TempDir {
    use std::os::unix::fs::PermissionsExt;

    let directory = tempfile::tempdir().expect("create tmux fixture directory");
    let executable = directory.path().join("tmux");
    std::fs::write(
        &executable,
        "#!/bin/sh\ncase \"$*\" in\n  -V) printf 'tmux test\\n' ;;\n  'list-sessions -F #{session_name}') printf 'work\\n' ;;\n  *) printf 'unexpected tmux args: %s\\n' \"$*\" >&2; exit 64 ;;\nesac\n",
    )
    .expect("write tmux fixture");
    std::fs::set_permissions(&executable, std::fs::Permissions::from_mode(0o755))
        .expect("chmod tmux fixture");
    directory
}

fn path_with(directory: &std::path::Path) -> std::ffi::OsString {
    std::env::join_paths(
        std::iter::once(directory.to_path_buf()).chain(std::env::split_paths(
            &std::env::var_os("PATH").unwrap_or_default(),
        )),
    )
    .expect("join fixture PATH")
}

#[test]
fn real_process_launcher_sets_the_test_owned_data_home() {
    let data_home = tempfile::tempdir().unwrap();
    let command = bin_with_data_home(data_home.path());
    let configured = command
        .get_envs()
        .find(|(name, _)| *name == "XDG_DATA_HOME")
        .and_then(|(_, value)| value);

    assert_eq!(configured, Some(data_home.path().as_os_str()));
}

#[test]
fn status_json_reports_no_listener_in_fresh_dir() {
    let _port_guard = lock_port_allocator();
    let dir = tempfile::tempdir().unwrap();
    let data_home = tempfile::tempdir().unwrap();
    let tmux = tmux_fixture();
    let port = free_port();
    let out = bin_with_data_home(data_home.path())
        .current_dir(dir.path())
        .env("MIMUX_PORT", port.to_string())
        .env("PATH", path_with(tmux.path()))
        .args(["--mux", "tmux", "status", "--json"])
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
    assert_eq!(v["muxOnPath"], true);
    assert!(v.get("zellijOnPath").is_none());
    assert_eq!(v["sessions"], serde_json::json!(["work"]));
}

#[test]
fn hermetic_status_does_not_select_a_multiplexer() {
    let data_home = tempfile::tempdir().unwrap();
    let out = bin_with_data_home(data_home.path())
        .args(["--hermetic", "status", "--json"])
        .output()
        .unwrap();

    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("hermetic mode has no multiplexer"));
}

#[test]
fn up_status_down_cycle() {
    use std::{
        net::TcpStream,
        time::{Duration, Instant},
    };

    let _port_guard = lock_port_allocator();
    let dir = tempfile::tempdir().unwrap();
    let data_home = tempfile::tempdir().unwrap();
    let port = free_port();
    let ps = port.to_string();

    let out = bin_with_data_home(data_home.path())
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
    assert!(data_home.path().join("mimux/mimux.db").is_file());
    assert!(TcpStream::connect(("127.0.0.1", port)).is_ok());

    let out2 = bin_with_data_home(data_home.path())
        .current_dir(dir.path())
        .args(["up", "--port", &ps])
        .output()
        .unwrap();
    assert!(!out2.status.success(), "second up must refuse");

    let out = bin_with_data_home(data_home.path())
        .current_dir(dir.path())
        .env("MIMUX_PORT", &ps)
        .args(["status", "--json"])
        .output()
        .unwrap();
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["loopbackOnly"], true, "status: {v}");
    assert!(v["pid"].is_number());

    let out = bin_with_data_home(data_home.path())
        .current_dir(dir.path())
        .arg("down")
        .output()
        .unwrap();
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

    let out = bin_with_data_home(data_home.path())
        .current_dir(dir.path())
        .arg("down")
        .output()
        .unwrap();
    assert!(out.status.success());
}

#[test]
fn up_refuses_a_port_owned_by_another_process() {
    let _port_guard = lock_port_allocator();
    let directory = tempfile::tempdir().unwrap();
    let data_home = tempfile::tempdir().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();

    let output = bin_with_data_home(data_home.path())
        .current_dir(directory.path())
        .args(["up", "--port", &port.to_string()])
        .output()
        .unwrap();

    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("already in use"),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(!directory.path().join(".run/serve.pid").exists());
}

#[test]
fn pick_exits_cleanly_on_eof() {
    // Null stdin models a closed PTY and must terminate the picker.
    let data_home = tempfile::tempdir().unwrap();
    let tmux = tmux_fixture();
    let out = bin_with_data_home(data_home.path())
        .env("PATH", path_with(tmux.path()))
        .args(["--mux", "tmux", "pick"])
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(String::from_utf8_lossy(&out.stdout).contains("tmux sessions"));
}
