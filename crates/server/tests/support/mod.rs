use std::{
    net::{TcpListener, TcpStream},
    process::Child,
    sync::{Mutex, MutexGuard},
    thread,
    time::{Duration, Instant},
};

static PORT_ALLOCATOR: Mutex<()> = Mutex::new(());

pub fn lock_port_allocator() -> MutexGuard<'static, ()> {
    PORT_ALLOCATOR
        .lock()
        .expect("port allocator mutex poisoned")
}

pub fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .expect("bind ephemeral port")
        .local_addr()
        .expect("read ephemeral port")
        .port()
}

/// A running `sapp-serve` child bound to an ephemeral port, owned for the whole
/// test. Reaps on `Drop` — including if `wait_until_listening` panics during
/// startup — so no test needs its own `KillOnDrop`. `Drop` is best-effort
/// (`kill`/`wait` may find the child already gone) and never panics.
pub struct ServerProcess {
    child: Option<Child>,
    port: u16,
}

impl ServerProcess {
    pub fn port(&self) -> u16 {
        self.port
    }

    /// The server process's OS pid — for locating its child processes under
    /// `/proc` (the child is present until `Drop`).
    // ? Each `tests/*.rs` file compiles this module as its own crate, so
    // ? `pid()` reads as dead code in the binaries that don't call it.
    #[allow(dead_code)]
    pub fn pid(&self) -> u32 {
        self.child.as_ref().expect("child present until drop").id()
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

/// Blocking GET returning (status, content-type, body).
// ? Each `tests/*.rs` file compiles this module as its own crate, so the
// ? helper reads as dead code in the binaries that don't call it.
#[allow(dead_code)]
pub fn http_get(port: u16, path: &str) -> (u16, String, String) {
    let url = format!("http://127.0.0.1:{port}{path}");
    let resp = reqwest::blocking::get(&url).expect("HTTP GET failed");
    let status = resp.status().as_u16();
    let ctype = resp
        .headers()
        .get("content-type")
        .map(|v| v.to_str().unwrap_or_default().to_string())
        .unwrap_or_default();
    (status, ctype, resp.text().expect("body text"))
}

pub fn spawn_on_free_port(spawn: impl FnOnce(u16) -> Child) -> ServerProcess {
    let _port_guard = lock_port_allocator();
    let port = free_port();
    // Own the child before the readiness wait, so a startup panic still reaps.
    let mut server = ServerProcess {
        child: Some(spawn(port)),
        port,
    };
    wait_until_listening(
        port,
        server.child.as_mut().expect("child present during startup"),
    );
    server
}

fn wait_until_listening(port: u16, child: &mut Child) {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if TcpStream::connect(("127.0.0.1", port)).is_ok() {
            return;
        }
        if let Some(status) = child.try_wait().expect("poll child status") {
            panic!("sapp-serve exited before listening on 127.0.0.1:{port}: {status}");
        }
        assert!(
            Instant::now() < deadline,
            "sapp-serve did not listen on 127.0.0.1:{port} within 5s"
        );
        thread::sleep(Duration::from_millis(20));
    }
}
