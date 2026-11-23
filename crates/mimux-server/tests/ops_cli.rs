#![cfg(target_os = "linux")]
#![allow(clippy::unwrap_used, reason = "unwrap can be used in test setup")]

//! Runs operational CLI behavior tests against the compiled server binary.

use std::{
    net::TcpListener,
    path::Path,
    process::{Command, Output, Stdio},
    sync::{Mutex, MutexGuard},
};

use crate::support;

static PORT_ALLOCATOR: Mutex<()> = Mutex::new(());

/// Keeps the data and state at the top of `data_home`, where these tests inspect them.
fn bin_with_data_home(data_home: &Path) -> Command {
    let mut command = support::server_command(data_home, &[]);
    command.env("XDG_DATA_HOME", data_home);
    command.env("XDG_STATE_HOME", data_home);
    command
}

struct StatusFixture {
    directory: tempfile::TempDir,
    data_home: tempfile::TempDir,
    tmux: tempfile::TempDir,
}

struct DetachedServerGuard<'a> {
    pid: i32,
    directory: &'a Path,
}

impl Drop for DetachedServerGuard<'_> {
    fn drop(&mut self) {
        let process = std::path::PathBuf::from(format!("/proc/{}", self.pid));
        let Ok(executable) = Path::new(env!("CARGO_BIN_EXE_mimux-dev")).canonicalize() else {
            return;
        };
        if std::fs::read_link(process.join("cwd")).ok().as_deref() == Some(self.directory)
            && std::fs::read_link(process.join("exe")).ok() == Some(executable)
        {
            let _ = nix::sys::signal::kill(
                nix::unistd::Pid::from_raw(self.pid),
                nix::sys::signal::Signal::SIGKILL,
            );
        }
    }
}

impl StatusFixture {
    fn new() -> Self {
        Self {
            directory: tempfile::tempdir().unwrap(),
            data_home: tempfile::tempdir().unwrap(),
            tmux: tmux_fixture(),
        }
    }

    fn command(&self, port: u16) -> Command {
        let mut command = bin_with_data_home(self.data_home.path());
        command
            .current_dir(self.directory.path())
            .env("MIMUX_PORT", port.to_string())
            .env("PATH", path_with(self.tmux.path()))
            .args(["--mux", "tmux", "status"]);
        command
    }
}

fn assert_success(output: &Output) {
    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

fn lock_port_allocator() -> MutexGuard<'static, ()> {
    PORT_ALLOCATOR.lock().unwrap()
}

fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

fn tmux_fixture() -> tempfile::TempDir {
    use std::os::unix::fs::PermissionsExt;

    let directory = tempfile::tempdir().unwrap();
    let executable = directory.path().join("tmux");
    std::fs::write(
        &executable,
        "#!/bin/sh\ncase \"$*\" in\n  -V) printf 'tmux test\\n' ;;\n  'list-sessions -F #{session_name}:#{session_attached}') if [ -n \"$MIMUX_TEST_TMUX_FAIL\" ]; then printf 'session inspection failed\\n' >&2; exit 64; fi; printf 'work:0\\n' ;;\n  *) printf 'unexpected tmux args: %s\\n' \"$*\" >&2; exit 64 ;;\nesac\n",
    ).unwrap();
    std::fs::set_permissions(&executable, std::fs::Permissions::from_mode(0o755)).unwrap();
    directory
}

fn path_with(directory: &std::path::Path) -> std::ffi::OsString {
    std::env::join_paths(
        std::iter::once(directory.to_path_buf()).chain(std::env::split_paths(
            &std::env::var_os("PATH").unwrap_or_default(),
        )),
    )
    .unwrap()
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
    let fixture = StatusFixture::new();
    let port = free_port();
    let out = fixture.command(port).arg("--json").output().unwrap();
    assert_success(&out);
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["port"], port);
    assert_eq!(v["listeners"], serde_json::json!([]));
    assert_eq!(v["loopback_only"], false);
    assert!(v["pid"].is_null());
    assert_eq!(v["mux_on_path"], true);
    assert_eq!(v["sessions"], serde_json::json!(["work"]));
    assert_eq!(out.stderr, b"");
}

#[test]
fn status_and_picker_report_session_inspection_failure() {
    let _port_guard = lock_port_allocator();
    let fixture = StatusFixture::new();
    let port = free_port();
    for json in [false, true] {
        let mut command = fixture.command(port);
        command.env("MIMUX_TEST_TMUX_FAIL", "1");
        if json {
            command.arg("--json");
        }
        let output = command.output().unwrap();
        assert!(!output.status.success());
        assert!(String::from_utf8_lossy(&output.stderr).contains("session inspection failed"));
        assert_eq!(output.stdout, b"");
    }
    let output = bin_with_data_home(fixture.data_home.path())
        .current_dir(fixture.directory.path())
        .env("PATH", path_with(fixture.tmux.path()))
        .env("MIMUX_TEST_TMUX_FAIL", "1")
        .args(["--mux", "tmux", "pick"])
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("session inspection failed"));
    assert_eq!(output.stdout, b"");
}

#[test]
fn status_text_reports_absent_listener_and_process() {
    let _port_guard = lock_port_allocator();
    let fixture = StatusFixture::new();
    let port = free_port();

    let output = fixture.command(port).output().unwrap();

    assert_success(&output);
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        format!("listener: none on port {port}\nprocess: not running\n\ntmux sessions:\n  work\n")
    );
    assert_eq!(output.stderr, b"");
}

#[test]
fn status_text_reports_non_loopback_listener_as_a_warning() {
    let _port_guard = lock_port_allocator();
    let fixture = StatusFixture::new();
    let listener = TcpListener::bind("0.0.0.0:0").unwrap();
    let port = listener.local_addr().unwrap().port();

    let output = fixture.command(port).output().unwrap();

    assert_success(&output);
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "process: not running\n\ntmux sessions:\n  work\n"
    );
    assert_eq!(
        String::from_utf8_lossy(&output.stderr),
        format!("warning: non-loopback listener at 0.0.0.0:{port}\n")
    );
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
    let fixture = StatusFixture::new();
    support::migrate_data_home(fixture.data_home.path());
    let port = free_port();
    let ps = port.to_string();

    let out = bin_with_data_home(fixture.data_home.path())
        .current_dir(fixture.directory.path())
        .env("PATH", path_with(fixture.tmux.path()))
        .args(["up", "--port", &ps])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "up failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let pidfile = fixture.directory.path().join(".run/serve.pid");
    let pid = std::fs::read_to_string(&pidfile).unwrap();
    let _server = DetachedServerGuard {
        pid: pid.trim().parse().unwrap(),
        directory: fixture.directory.path(),
    };
    assert_eq!(
        std::fs::read_to_string(format!("/proc/{}/comm", pid.trim())).unwrap(),
        "mimux-dev\n"
    );
    assert!(fixture.directory.path().join(".run/serve.pid").is_file());
    assert!(fixture.data_home.path().join("mimux/mimux.db").is_file());
    assert!(TcpStream::connect(("127.0.0.1", port)).is_ok());

    let out2 = bin_with_data_home(fixture.data_home.path())
        .current_dir(fixture.directory.path())
        .env("PATH", path_with(fixture.tmux.path()))
        .args(["up", "--port", &ps])
        .output()
        .unwrap();
    assert!(!out2.status.success(), "second up must refuse");

    let out = fixture.command(port).arg("--json").output().unwrap();
    assert_success(&out);
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["listeners"], serde_json::json!(["127.0.0.1"]));
    assert_eq!(v["loopback_only"], true, "status: {v}");
    assert_eq!(v["pid"], pid.trim().parse::<u32>().unwrap());
    assert_eq!(out.stderr, b"");

    let out = fixture.command(port).output().unwrap();
    assert_success(&out);
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        format!(
            "listener: local-only at 127.0.0.1:{port}\nprocess: running (pid {})\n\ntmux sessions:\n  work\n",
            pid.trim()
        )
    );
    assert_eq!(out.stderr, b"");

    let out = bin_with_data_home(fixture.data_home.path())
        .current_dir(fixture.directory.path())
        .arg("down")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "down failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(!fixture.directory.path().join(".run/serve.pid").exists());
    let deadline = Instant::now() + Duration::from_secs(3);
    while TcpStream::connect(("127.0.0.1", port)).is_ok() {
        assert!(Instant::now() < deadline, "listener still up after down");
        std::thread::sleep(Duration::from_millis(100));
    }

    let out = bin_with_data_home(fixture.data_home.path())
        .current_dir(fixture.directory.path())
        .arg("down")
        .output()
        .unwrap();
    assert!(out.status.success());
}

#[test]
fn down_discards_a_foreign_pid_without_signalling_it() {
    let fixture = StatusFixture::new();
    let run = fixture.directory.path().join(".run");
    std::fs::create_dir(&run).unwrap();
    let pidfile = run.join("serve.pid");
    std::fs::write(&pidfile, std::process::id().to_string()).unwrap();

    let output = bin_with_data_home(fixture.data_home.path())
        .current_dir(fixture.directory.path())
        .arg("down")
        .output()
        .unwrap();

    assert_success(&output);
    assert!(String::from_utf8_lossy(&output.stdout).contains("serve.pid is stale"));
    assert!(!pidfile.exists());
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

fn herdr_core_fixture() -> tempfile::TempDir {
    use std::os::unix::fs::PermissionsExt;

    let directory = tempfile::tempdir().unwrap();
    let executable = directory.path().join("hc");
    std::fs::write(
        &executable,
        "#!/bin/sh\ncase \"$*\" in\n  --version) printf 'hc test\\n' ;;\n  'ls --json') printf '%s\\n' '{\"terminals\":[{\"address\":\"t1\",\"name\":\"work\",\"state\":\"live\"}]}' ;;\n  *) printf 'unexpected hc args: %s\\n' \"$*\" >&2; exit 64 ;;\nesac\n",
    ).unwrap();
    std::fs::set_permissions(&executable, std::fs::Permissions::from_mode(0o755)).unwrap();
    directory
}

fn save_terminal_shell_lifecycle(data_home: &Path, lifecycle: &'static str) {
    support::migrate_data_home(data_home);
    let database_path = mimux_infra::db::database_path_in(data_home);
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(async move {
            let mut connection = mimux_infra::db::connect_existing(&database_path)
                .await
                .unwrap();
            sqlx::query("UPDATE system_settings SET terminal_shell_lifecycle = ?1")
                .bind(lifecycle)
                .execute(&mut connection)
                .await
                .unwrap();
        });
}

#[test]
fn status_without_mux_lists_the_saved_multiplexer() {
    let _port_guard = lock_port_allocator();
    let directory = tempfile::tempdir().unwrap();
    let data_home = tempfile::tempdir().unwrap();
    save_terminal_shell_lifecycle(data_home.path(), "herdr-core");
    let hc = herdr_core_fixture();
    let port = free_port();

    let output = bin_with_data_home(data_home.path())
        .current_dir(directory.path())
        .env("MIMUX_PORT", port.to_string())
        .env("PATH", path_with(hc.path()))
        .arg("status")
        .output()
        .unwrap();

    assert_success(&output);
    assert!(
        String::from_utf8_lossy(&output.stdout).ends_with("\nherdr-core sessions:\n  work\n"),
        "stdout: {}",
        String::from_utf8_lossy(&output.stdout)
    );
    assert_eq!(output.stderr, b"");
}

#[test]
fn status_without_mux_uses_tmux_when_the_saved_lifecycle_is_direct_shells() {
    let _port_guard = lock_port_allocator();
    let fixture = StatusFixture::new();
    save_terminal_shell_lifecycle(fixture.data_home.path(), "shell");
    let port = free_port();

    let output = bin_with_data_home(fixture.data_home.path())
        .current_dir(fixture.directory.path())
        .env("MIMUX_PORT", port.to_string())
        .env("PATH", path_with(fixture.tmux.path()))
        .args(["status", "--json"])
        .output()
        .unwrap();

    assert_success(&output);
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["sessions"], serde_json::json!(["work"]));
    assert_eq!(output.stderr, b"");
}

#[test]
fn status_without_mux_or_database_uses_tmux_and_creates_no_database() {
    let _port_guard = lock_port_allocator();
    let fixture = StatusFixture::new();
    let port = free_port();

    let output = bin_with_data_home(fixture.data_home.path())
        .current_dir(fixture.directory.path())
        .env("MIMUX_PORT", port.to_string())
        .env("PATH", path_with(fixture.tmux.path()))
        .args(["status", "--json"])
        .output()
        .unwrap();

    assert_success(&output);
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["sessions"], serde_json::json!(["work"]));
    assert_eq!(output.stderr, b"");
    assert!(!mimux_infra::db::database_path_in(fixture.data_home.path()).exists());
}

#[test]
fn a_picker_gives_the_sessions_it_starts_the_port_its_server_exports() {
    use std::os::unix::fs::PermissionsExt;

    let data_home = tempfile::tempdir().unwrap();
    let tools = tempfile::tempdir().unwrap();
    for (name, contents) in [
        ("tmux", "#!/bin/sh\nprintf '%s\\n' \"$*\" >> \"$0.calls\"\n"),
        (
            "systemd-run",
            "#!/bin/sh\nwhile [ \"$1\" != -- ]; do shift; done\nshift\nexec \"$@\"\n",
        ),
    ] {
        let path = tools.path().join(name);
        std::fs::write(&path, contents).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    for exported in [&[][..], &["--terminal-instance-port", "7683"][..]] {
        let output = bin_with_data_home(data_home.path())
            .env("PATH", path_with(tools.path()))
            .args(["--mux", "tmux", "pick", "--attach", "work"])
            .args(exported)
            .stdin(Stdio::null())
            .output()
            .unwrap();
        assert_success(&output);
    }

    assert_eq!(
        std::fs::read_to_string(tools.path().join("tmux.calls")).unwrap(),
        "-u new-session -A -s work\n-u new-session -A -s work -e MIMUX_PORT=7683\n"
    );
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
