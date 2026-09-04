#![allow(
    dead_code,
    reason = "support is compiled separately for each integration test"
)]
#![allow(clippy::unwrap_used, reason = "unwrap can be used in test setup")]

use std::{
    net::{TcpListener, TcpStream},
    path::Path,
    process::Child,
    sync::{Mutex, MutexGuard},
    thread,
    time::{Duration, Instant},
};

static PORT_ALLOCATOR: Mutex<()> = Mutex::new(());

/// Migrates the isolated data home before a process-boundary server test starts.
pub fn migrate_data_home(data_home: &Path) {
    let database_path = mimux_infra::db::database_path_in(data_home);
    std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async move {
            let pool = mimux_infra::db::build_migration_pool(&database_path)
                .await
                .unwrap();
            mimux_infra::db::migrate_database(&database_path, &pool)
                .await
                .unwrap();
            pool.close().await;
        });
    })
    .join()
    .unwrap();
}

pub fn lock_port_allocator() -> MutexGuard<'static, ()> {
    PORT_ALLOCATOR.lock().unwrap()
}

pub fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

/// Owns a running server and reaps it on drop, including after a readiness panic.
/// Cleanup is best-effort and never panics.
pub struct ServerProcess {
    child: Option<Child>,
    port: u16,
}

impl ServerProcess {
    pub fn port(&self) -> u16 {
        self.port
    }

    /// Returns the server PID for `/proc` child-process assertions.
    pub fn pid(&self) -> u32 {
        self.child.as_ref().unwrap().id()
    }

    /// Replaces the child on the same port and waits for the new process to accept connections.
    pub fn restart(mut self, spawn: impl FnOnce(u16) -> Child) -> Self {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        let mut restarted = Self {
            child: Some(spawn(self.port)),
            port: self.port,
        };
        wait_until_listening(self.port, restarted.child.as_mut().unwrap());
        restarted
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

/// Performs a blocking GET and returns status, content type, and body.
pub fn http_get(port: u16, path: &str) -> (u16, String, String) {
    let url = format!("http://127.0.0.1:{port}{path}");
    let resp = reqwest::blocking::get(&url).unwrap();
    let status = resp.status().as_u16();
    let ctype = resp
        .headers()
        .get("content-type")
        .map(|v| v.to_str().unwrap_or_default().to_string())
        .unwrap_or_default();
    (status, ctype, resp.text().unwrap())
}

/// Starts a server on an ephemeral port and waits until it accepts connections.
pub fn spawn_on_free_port(spawn: impl FnOnce(u16) -> Child) -> ServerProcess {
    let _port_guard = lock_port_allocator();
    let port = free_port();
    let mut server = ServerProcess {
        child: Some(spawn(port)),
        port,
    };
    wait_until_listening(port, server.child.as_mut().unwrap());
    server
}

fn wait_until_listening(port: u16, child: &mut Child) {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if TcpStream::connect(("127.0.0.1", port)).is_ok() {
            return;
        }
        let status = child.try_wait().unwrap();
        assert!(
            status.is_none(),
            "mimux-server exited before listening on 127.0.0.1:{port}: {status:?}"
        );
        assert!(
            Instant::now() < deadline,
            "mimux-server did not listen on 127.0.0.1:{port} within 5s"
        );
        thread::sleep(Duration::from_millis(20));
    }
}
