#![cfg(test)]

//! Drives server shutdown and restart through the real process boundary.

#![cfg(target_os = "linux")]

use std::{
    net::{TcpListener, TcpStream},
    path::Path,
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant},
};

use nix::{
    sys::signal::{Signal, kill},
    unistd::Pid,
};

const PROCESS_TIMEOUT: Duration = Duration::from_secs(5);
const POLL_INTERVAL: Duration = Duration::from_millis(20);

struct ServerProcess {
    child: Option<Child>,
    port: u16,
}

impl ServerProcess {
    fn start(port: u16, data_home: &Path) -> Self {
        let child = Command::new(env!("CARGO_BIN_EXE_mimux-server"))
            .args(["--port", &port.to_string(), "--interface", "127.0.0.1"])
            .env("XDG_DATA_HOME", data_home)
            .env("XDG_STATE_HOME", data_home)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let mut server = Self {
            child: Some(child),
            port,
        };
        server.wait_until_listening();
        server
    }

    fn stop(&mut self) {
        let child = self.child.as_mut().unwrap();
        let process_id = i32::try_from(child.id()).unwrap();
        kill(Pid::from_raw(process_id), Signal::SIGTERM).unwrap();
        assert!(
            wait_for_exit(child, PROCESS_TIMEOUT),
            "mimux-server did not stop within {PROCESS_TIMEOUT:?}"
        );
        self.child = None;
    }

    fn wait_until_listening(&mut self) {
        let deadline = Instant::now() + PROCESS_TIMEOUT;
        let child = self.child.as_mut().unwrap();
        while TcpStream::connect(("127.0.0.1", self.port)).is_err() {
            let status = child.try_wait().unwrap();
            assert!(
                status.is_none(),
                "mimux-server exited before listening: {status:?}"
            );
            assert!(
                Instant::now() < deadline,
                "mimux-server did not listen within {PROCESS_TIMEOUT:?}"
            );
            thread::sleep(POLL_INTERVAL);
        }
    }
}

impl Drop for ServerProcess {
    fn drop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

fn wait_for_exit(child: &mut Child, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(_)) => return true,
            Ok(None) => {}
            Err(_) => return false,
        }
        if Instant::now() >= deadline {
            return false;
        }
        thread::sleep(POLL_INTERVAL);
    }
}

fn wait_for_port_release(port: u16) {
    let deadline = Instant::now() + PROCESS_TIMEOUT;
    while TcpStream::connect(("127.0.0.1", port)).is_ok() {
        assert!(
            Instant::now() < deadline,
            "port {port} remained bound after server shutdown"
        );
        thread::sleep(POLL_INTERVAL);
    }
}

#[test]
fn startup_creates_and_migrates_a_missing_database_before_listening() {
    let port = free_port();
    let data_home = tempfile::tempdir().unwrap();
    let database_path = mimux_infra::db::database_path_in(data_home.path());

    assert!(!database_path.exists());
    let mut server = ServerProcess::start(port, data_home.path());

    assert!(database_path.exists());
    server.stop();
}

#[test]
fn graceful_shutdown_releases_the_port_for_an_immediate_restart() {
    let port = free_port();
    let data_home = tempfile::tempdir().unwrap();

    let mut first = ServerProcess::start(port, &data_home.path().join("first"));
    first.stop();
    wait_for_port_release(port);

    let mut second = ServerProcess::start(port, &data_home.path().join("second"));
    second.stop();
    wait_for_port_release(port);
}
