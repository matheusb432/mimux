#![allow(
    dead_code,
    reason = "support is compiled separately for each integration test"
)]
#![allow(clippy::unwrap_used, reason = "unwrap can be used in test setup")]

//! A real server in an isolated environment, and tab terminals attached to it.
//!
//! The server's environment is built from scratch, as in the server's own test support, so it can
//! reach no user state; its `PATH` searches the fixture's executables first.

pub mod desktop;

use std::{
    io::{BufRead as _, BufReader, Read as _},
    net::TcpStream,
    num::{NonZeroU16, NonZeroU32},
    os::unix::fs::PermissionsExt as _,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

use mimux_client::MimuxClient;
use mimux_gui::{
    server_access::ServerAccess,
    tab_terminal::{
        AttachmentState, TabTerminal, TabTerminalEvents, TabTerminalOptions,
        TerminalStreamConnector,
    },
};
use mimux_models::{
    HostSession,
    connections::{ConnectionCredential, ConnectionOrigin},
    ghostty::config::ImageStorageLimit,
};
use mimux_terminal_engine::{
    CellPixelSize, CursorShape, EngineOptions, GridSize, Padding, Rgb, SurfaceLayout,
    TerminalDefaults,
};
use mimux_wire::terminal::TerminalVisibility;

/// Bounds every wait on the server or a tab terminal.
pub const WAIT_MAX: Duration = Duration::from_secs(30);
const STARTUP_WAIT_MAX: Duration = Duration::from_secs(10);
const CREDENTIAL_BYTES: [u8; 32] = [0x42; 32];

/// The program stub multiplexers attach: it reports `$ATTACHED` and its size on start and answers
/// lines; `exit` and `detach` end the session and `drop` fails as `ssh` does when it loses the
/// host.
pub const ATTACHED_PROGRAM: &str = r#"
    stty -echo -icanon min 1
    printf '%s %s\n' "$ATTACHED" "$(stty size)"
    while :; do
      IFS= read -r line || exit 0
      case "$line" in
        exit|detach) exit 0 ;;
        drop) exit 255 ;;
        bell) printf '\a' ;;
        size) printf 'SIZE %s\n' "$(stty size)" ;;
        title) printf '\033]2;fixture title\007' ;;
        query) printf '\033[c'; IFS= read -r -d c answer; printf 'ANSWER %s\n' "${answer#?}" ;;
        *) printf 'ECHO %s\n' "$line" ;;
      esac
    done
"#;

pub struct Server {
    root: tempfile::TempDir,
    child: Child,
    port: u16,
}

impl Server {
    /// Starts a server whose `PATH` finds `executables` first, with `config` as its configuration,
    /// which names the machine `test-host` unless its `[remote]` table names it.
    pub fn start(executables: &Path, config: &str) -> Self {
        let root = tempfile::tempdir().unwrap();
        std::fs::write(root.path().join("config.toml"), named_config(config)).unwrap();
        migrate_data_home(&root.path().join("xdg-data"));
        let mut child = spawn(root.path(), executables, 0);
        let port = bound_port(&mut child);
        wait_until_listening(port, &mut child);
        Self { root, child, port }
    }

    /// Kills the server without a graceful shutdown and starts another on the same port, as a
    /// crash and service restart would.
    pub fn restart(&mut self, executables: &Path) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        self.child = spawn(self.root.path(), executables, self.port);
        assert_eq!(bound_port(&mut self.child), self.port);
        wait_until_listening(self.port, &mut self.child);
    }

    pub const fn port(&self) -> u16 {
        self.port
    }

    /// The directory holding the server's configuration and its `xdg-*` homes.
    pub fn root(&self) -> &Path {
        self.root.path()
    }

    /// The default tmux server socket the server inspects, where agents report from.
    pub fn tmux_socket(&self) -> String {
        use std::os::unix::fs::MetadataExt as _;

        let directory = std::fs::canonicalize(self.root.path().join("tmux-tmpdir")).unwrap();
        let user = std::fs::metadata(self.root.path()).unwrap().uid();
        directory
            .join(format!("tmux-{user}"))
            .join("default")
            .to_string_lossy()
            .into_owned()
    }

    pub fn access(&self) -> ServerAccess {
        ServerAccess::loopback(
            self.port,
            &ConnectionCredential::from_bytes(CREDENTIAL_BYTES),
        )
        .unwrap()
    }

    pub async fn client(&self) -> MimuxClient {
        self.access().connect().await.unwrap()
    }

    pub async fn connector(&self) -> TerminalStreamConnector {
        TerminalStreamConnector::new(
            self.client().await,
            ConnectionOrigin::parse(&format!("http://127.0.0.1:{}", self.port)).unwrap(),
        )
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// `config` with `[remote] name`, which a server refuses to start without, set to `test-host`.
fn named_config(config: &str) -> String {
    const NAMED: &str = "[remote]\nname = \"test-host\"\n";
    if config.contains("[remote]\nname") {
        config.to_owned()
    } else if config.contains("[remote]\n") {
        config.replacen("[remote]\n", NAMED, 1)
    } else {
        format!("{NAMED}\n{config}")
    }
}

fn spawn(root: &Path, executables: &Path, port: u16) -> Child {
    let directory = |name: &str| {
        let path = root.join(name);
        std::fs::create_dir_all(&path).unwrap();
        path
    };
    let runtime = directory("xdg-runtime");
    std::fs::set_permissions(&runtime, std::fs::Permissions::from_mode(0o700)).unwrap();
    let inherited_path = std::env::var_os("PATH").unwrap_or_default();
    let path = std::env::join_paths(
        std::iter::once(executables.to_path_buf()).chain(std::env::split_paths(&inherited_path)),
    )
    .unwrap();
    Command::new(env!("CARGO_BIN_EXE_mimux-gui-test-server"))
        .env_clear()
        .env("PATH", path)
        .env("HOME", directory("home"))
        .env("XDG_CONFIG_HOME", directory("xdg-config"))
        .env("XDG_DATA_HOME", directory("xdg-data"))
        .env("XDG_STATE_HOME", directory("xdg-state"))
        .env("XDG_CACHE_HOME", directory("xdg-cache"))
        .env("XDG_RUNTIME_DIR", runtime)
        .env("TMUX_TMPDIR", directory("tmux-tmpdir"))
        .env("LOOM_DATA_DIR", directory("loom-data"))
        .env("MIMUX_CONFIG", root.join("config.toml"))
        .env("SHELL", "/bin/sh")
        .env("LANG", "C.UTF-8")
        .current_dir(root)
        .args(["--port", &port.to_string(), "--interface", "127.0.0.1"])
        .args(["--mux", "tmux", "--webtransport-port", "0"])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap()
}

fn credential() -> String {
    ConnectionCredential::from_bytes(CREDENTIAL_BYTES)
        .expose()
        .to_owned()
}

fn migrate_data_home(data_home: &Path) {
    let directory = data_home.join("mimux");
    let _ = mimux_infra::connections::host_credential(&directory).unwrap();
    std::fs::write(
        directory.join(mimux_models::connections::HostCredentialFile::NAME),
        credential(),
    )
    .unwrap();
    let database_path = mimux_infra::db::database_path_in(data_home);
    std::thread::spawn(move || {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(async move {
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

/// Reads the listener the server reports on its first line, then keeps draining its output.
fn bound_port(child: &mut Child) -> u16 {
    let stdout = child.stdout.take().unwrap();
    let (sender, receiver) = std::sync::mpsc::sync_channel(1);
    std::thread::spawn(move || {
        let mut reader = BufReader::new(stdout);
        let mut line = String::new();
        let _ = reader.by_ref().take(1024).read_line(&mut line);
        let _ = sender.send(line);
        let _ = std::io::copy(&mut reader, &mut std::io::sink());
    });
    let line = receiver.recv_timeout(STARTUP_WAIT_MAX).unwrap();
    let port = line
        .strip_prefix("mimux-server up: http://")
        .and_then(|rest| rest.split_whitespace().next())
        .and_then(|address| address.parse::<std::net::SocketAddr>().ok())
        .map(|address| address.port());
    assert!(port.is_some(), "the server reported no listener: {line:?}");
    port.unwrap()
}

fn wait_until_listening(port: u16, child: &mut Child) {
    let deadline = Instant::now() + STARTUP_WAIT_MAX;
    while TcpStream::connect(("127.0.0.1", port)).is_err() {
        assert!(child.try_wait().unwrap().is_none(), "the server exited");
        assert!(Instant::now() < deadline, "the server did not listen");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Writes an executable script named `name` into `directory`.
pub fn write_executable(directory: &Path, name: &str, script: &str) -> PathBuf {
    let path = directory.join(name);
    std::fs::write(&path, script).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path
}

pub fn layout(columns: u16, rows: u16) -> SurfaceLayout {
    SurfaceLayout {
        grid: GridSize::new(
            NonZeroU16::new(columns).unwrap(),
            NonZeroU16::new(rows).unwrap(),
        ),
        cell: CellPixelSize::new(NonZeroU32::new(8).unwrap(), NonZeroU32::new(16).unwrap()),
        padding: Padding::default(),
    }
}

/// An invented background the engine starts with, so a test can tell the defaults reached it.
pub const BACKGROUND_DEFAULT: Rgb = Rgb {
    red: 0x12,
    green: 0x34,
    blue: 0x56,
};

/// Engine defaults with [`BACKGROUND_DEFAULT`] and Ghostty's built-in palette.
pub fn defaults() -> TerminalDefaults {
    TerminalDefaults {
        foreground: Rgb {
            red: 0xf0,
            green: 0xe6,
            blue: 0xc8,
        },
        background: BACKGROUND_DEFAULT,
        cursor_color: None,
        palette: Box::new([None; 256]),
        cursor_shape: CursorShape::Block,
        cursor_blinking: true,
        image_storage_bytes_max: ImageStorageLimit::default().bytes(),
    }
}

pub async fn start_tab(
    server: &Server,
    target: HostSession,
    visibility: TerminalVisibility,
) -> (TabTerminal, TabTerminalEvents) {
    TabTerminal::start(
        &tokio::runtime::Handle::current(),
        server.connector().await,
        TabTerminalOptions {
            target,
            engine: EngineOptions {
                layout: layout(80, 24),
                scrollback_bytes_max: 1024 * 1024,
            },
            defaults: defaults(),
            visibility,
        },
    )
    .unwrap()
}

/// The engine's visible rows, as the renderer would read them.
pub fn screen(tab: &TabTerminal) -> String {
    tab.frame().with_frame(|frame| {
        frame
            .rows()
            .iter()
            .map(|row| row.text().trim_end().to_owned())
            .collect::<Vec<_>>()
            .join("\n")
    })
}

/// Waits until the published frame contains `text`.
pub async fn wait_for_screen(tab: &TabTerminal, text: &str) {
    let mut updates = tab.frame_updates();
    let found = tokio::time::timeout(WAIT_MAX, async {
        loop {
            if screen(tab).contains(text) {
                return;
            }
            updates.changed().await.unwrap();
        }
    })
    .await;
    assert!(
        found.is_ok(),
        "the screen never showed {text:?}:\n{}",
        screen(tab)
    );
}

/// Waits until the attachment reaches a state `accept` matches.
pub async fn wait_for_attachment(tab: &TabTerminal, accept: impl Fn(&AttachmentState) -> bool) {
    let mut attachment = tab.attachment();
    let reached = tokio::time::timeout(WAIT_MAX, attachment.wait_for(|state| accept(state)))
        .await
        .is_ok_and(|reached| reached.is_ok());
    assert!(reached, "the attachment stayed {:?}", *attachment.borrow());
}

/// Waits until `path` contains `text`.
pub async fn wait_for_file(path: &Path, text: &str) {
    let found = tokio::time::timeout(WAIT_MAX, async {
        while !std::fs::read_to_string(path).is_ok_and(|contents| contents.contains(text)) {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    assert!(
        found.is_ok(),
        "{} never contained {text:?}:\n{}",
        path.display(),
        std::fs::read_to_string(path).unwrap_or_default()
    );
}
