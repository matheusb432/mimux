#![allow(clippy::unwrap_used, reason = "unwrap can be used in test setup")]

//! A real server in an isolated environment, and tab terminals attached to it.
//!
//! The server's environment is built from scratch, as in the server's own test support, so it can
//! reach no user state. Its `PATH` searches the fixture's executables, then stand-ins that fail
//! for the tools that reach the user's agents, hosts, tailnet, repositories, and tasks, then the
//! system's tools. What it writes on stderr is kept beside its configuration and printed when a
//! test fails.

pub mod desktop;

use std::{
    fs::File,
    io::{BufRead as _, BufReader, Read as _, Seek as _, SeekFrom},
    net::TcpStream,
    num::{NonZeroU16, NonZeroU32},
    os::unix::fs::PermissionsExt as _,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

use mimux_client::{MimuxClient, local_server::LocalEndpoint};
use mimux_gui::{
    server_access::ServerAccess,
    server_link::ServerLink,
    tab_terminal::{
        AttachmentState, TabTerminal, TabTerminalEvents, TabTerminalOptions,
        TerminalStreamConnector,
    },
};
use mimux_models::{
    HostSession, ProjectId, SessionName,
    connections::{ConfiguredServerPort, ConnectionOrigin},
    ghostty::config::{ClipboardWriteLimit, ImageStorageLimit},
};
use mimux_terminal_engine::{
    CellPixelSize, CursorShape, EngineOptions, GridSize, Padding, Rgb, SurfaceLayout,
    TerminalDefaults,
};
use mimux_wire::terminal::TerminalVisibility;

/// Bounds every wait on the server or a tab terminal.
pub const WAIT_MAX: Duration = Duration::from_secs(30);
const STARTUP_WAIT_MAX: Duration = Duration::from_secs(10);
/// Tools that reach the user's agents, repositories, tasks, hosts, and tailnet, which the server
/// finds as stand-ins that fail unless a fixture provides its own.
const STAND_INS: [&str; 6] = ["claude", "codex", "git", "pwf", "ssh", "tailscale"];
/// Where the server finds the system's tools after the fixture's executables and the stand-ins.
const SYSTEM_PATH: [&str; 2] = ["/usr/bin", "/bin"];
/// Inherited variables that show backtraces or collect coverage without naming user state.
const INHERITED_VARIABLES: [&str; 1] = ["RUST_BACKTRACE"];
const INHERITED_VARIABLE_PREFIXES: [&str; 2] = ["LLVM_", "CARGO_LLVM_COV"];
/// The file beside the stub executables that lists the server's networks in place of the
/// kernel's, as one line per network that `mimux-infra`'s listed network source reads.
pub const LOCAL_NETWORKS_FILE: &str = "local-networks";
/// How much of the end of the server's log a failing test prints.
const LOG_TAIL_BYTES_MAX: u64 = 64 * 1024;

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

/// Writes an `ssh` into `directory` that runs the one host the fixture's remote sessions are on,
/// whose files sit beside it, named `remote-*`:
///
/// - `remote-sessions` lists its sessions, initially `sessions`, and its pane scans print the panes
///   `remote-panes` holds, then one shell pane for each other session it runs, as a host's scans
///   list every session it runs.
/// - Its Mimux starts project and scratch sessions, which join `remote-sessions`, recording each
///   request in `remote-calls`.
/// - Its terminal relays run [`ATTACHED_PROGRAM`], which reports `REMOTE_ATTACHED`, as the
///   `mimux-gui-test-host-relay` stand-in describes: each records its session and visibility in
///   `remote-attachments`, waits while `remote-hold` exists, and records later visibility changes
///   in `remote-flags`. Each relay's process ID is kept in `remote-relays`.
/// - Its Mimux streams activity only while `remote-watch-frames` exists, replaying that file's
///   frames, and creates `remote-watching` once it does; otherwise its server is not running.
/// - While `remote-offline` exists, every connection fails as an unreachable host's does, and each
///   relay attempt is recorded in `remote-failed-connections`.
pub fn remote_host(directory: &Path, sessions: &[&str]) {
    let listed = sessions.join("\n") + "\n";
    std::fs::write(directory.join("remote-sessions"), listed).unwrap();
    std::fs::write(directory.join("remote-program"), ATTACHED_PROGRAM).unwrap();
    let script = r#"#!/bin/bash
directory="$(dirname "$0")"
for argument in "$@"; do remote="$argument"; done
if test -f "$directory/remote-offline"; then
  if [[ "$remote" == *"'terminal' 'relay'"* ]]; then
    printf 'failed\n' >> "$directory/remote-failed-connections"
  fi
  printf 'ssh: host unreachable\n' >&2
  exit 255
fi
case "$remote" in
  *"'terminal' 'list' '--json'"*)
    awk 'BEGIN { printf "[" } { printf "%s\"%s\"", (NR > 1 ? "," : ""), $0 } END { printf "]" }' \
      "$directory/remote-sessions" ;;
  *"'terminal' 'panes' '--json'"*)
    touch "$directory/remote-panes"
    awk -F '\t' 'BEGIN { printf "[" }
      FILENAME == ARGV[1] {
        described[$2] = 1
        printf "%s{\"session_name\":\"%s\",\"panes\":[{\"pane_id\":\"%s\",\"active\":%s,\"foreground_command\":\"%s\",\"title\":\"%s\"}]}",
          (printed++ ? "," : ""), $2, $1, ($3 == "1" ? "true" : "false"), $4, $5
        next
      }
      $1 != "" && !($1 in described) {
        described[$1] = 1
        printf "%s{\"session_name\":\"%s\",\"panes\":[{\"pane_id\":\"%%%d\",\"active\":true,\"foreground_command\":\"bash\",\"title\":\"\"}]}",
          (printed++ ? "," : ""), $1, 900 + FNR
      }
      END { printf "]" }' "$directory/remote-panes" "$directory/remote-sessions" ;;
  *"'project' 'sessions'"*)
    printf '%s\n' "$remote" >> "$directory/remote-calls"
    printf '%s\n' "${remote##* }" | tr -d "'" >> "$directory/remote-sessions" ;;
  *"'terminal' 'scratch'"*)
    printf '%s\n' "$remote" >> "$directory/remote-calls"
    name="$(printf '%s' "${remote##* }" | tr -d "'")"
    grep -qxF -- "$name" "$directory/remote-sessions" && name="$name-1"
    printf '%s\n' "$name" | tee -a "$directory/remote-sessions" ;;
  *"'terminal' 'activity' 'watch'"*)
    if ! test -f "$directory/remote-watch-frames"; then
      printf 'mimux: the server is not running\n' >&2
      exit 5
    fi
    touch "$directory/remote-watching"
    exec tail -c +1 -f "$directory/remote-watch-frames" ;;
  *"'terminal' 'relay'"*)
    printf '%s\n' "$$" >> "$directory/remote-relays"
    MIMUX_TEST_HOST_DIRECTORY="$directory" exec "@RELAY@" ;;
  *) exit 64 ;;
esac
"#;
    write_executable(
        directory,
        "ssh",
        &script.replace("@RELAY@", env!("CARGO_BIN_EXE_mimux-gui-test-host-relay")),
    );
}

/// Appends a frame of `notebook`'s activity stream, as its `mimux terminal activity watch`
/// relays it, to the `remote-watch-frames` that [`remote_host`] replays: each session's
/// attention revision in one generation and its title.
pub fn relay_remote_activity(directory: &Path, sessions: &[(&str, u64, &str)]) {
    use std::io::Write as _;

    use mimux_models::terminal_activity::{
        TerminalActivitySession, TerminalActivitySessionName, TerminalActivitySnapshot,
        TerminalAttentionVersion, TerminalSessionActivities, TerminalSessionActivity,
        TerminalTitle,
    };

    let activities = sessions.iter().map(|(name, revision, title)| {
        (
            TerminalActivitySession::local(
                TerminalActivitySessionName::try_new((*name).to_owned()).unwrap(),
            ),
            TerminalSessionActivity {
                attention: Some(TerminalAttentionVersion::new(41, *revision)),
                title: TerminalTitle::from_text(title),
                tool: None,
            },
        )
    });
    let frame = mimux_wire::terminal_activity::encode(&TerminalActivitySnapshot::Known(
        TerminalSessionActivities::try_new(activities).unwrap(),
    ));
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(directory.join("remote-watch-frames"))
        .unwrap();
    file.write_all(&u32::try_from(frame.len()).unwrap().to_be_bytes())
        .unwrap();
    file.write_all(&frame).unwrap();
}

/// The lines of the file at `path`, none while it does not exist.
pub fn lines(path: &Path) -> Vec<String> {
    std::fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .map(str::to_owned)
        .collect()
}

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
        write_stand_ins(&root.path().join("stand-ins"));
        migrate_data_home(&root.path().join("xdg-data"));
        let child = spawn(root.path(), executables, 0);
        // Built before the server reports its listener, so a failed start prints its log.
        let mut server = Self {
            root,
            child,
            port: 0,
        };
        server.port = bound_port(&mut server.child);
        wait_until_listening(server.port, &mut server.child);
        server
    }

    /// Kills the server without a graceful shutdown and starts another on the same port, as a
    /// crash and service restart would.
    pub fn restart(&mut self, executables: &Path) {
        self.stop();
        self.start_again(executables);
    }

    /// Kills the server without a graceful shutdown, leaving its port free and its data in place
    /// for [`Self::start_again`].
    pub fn stop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }

    /// Starts a server on the port and data of one that [`Self::stop`] stopped.
    pub fn start_again(&mut self, executables: &Path) {
        self.child = spawn(self.root.path(), executables, self.port);
        assert_eq!(bound_port(&mut self.child), self.port);
        wait_until_listening(self.port, &mut self.child);
    }

    /// The directory that holds the server's local socket, as `MIMUX_RUNTIME_DIR` names it.
    pub fn runtime_directory(&self) -> PathBuf {
        runtime_directory(self.root.path())
    }

    /// The home folder the server runs with.
    pub fn home(&self) -> PathBuf {
        self.root.path().join("home")
    }

    /// The end of what the server, and each server restarted in its place, wrote on stderr.
    pub fn log_tail(&self) -> String {
        let Ok(mut log) = File::open(log_path(self.root.path())) else {
            return String::new();
        };
        let length = log.metadata().map_or(0, |metadata| metadata.len());
        let _ = log.seek(SeekFrom::Start(length.saturating_sub(LOG_TAIL_BYTES_MAX)));
        let mut tail = Vec::new();
        let _ = log.read_to_end(&mut tail);
        String::from_utf8_lossy(&tail).into_owned()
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

    /// The server as a window reaches it, reporting to `link`.
    pub fn access_sharing(&self, link: ServerLink) -> ServerAccess {
        let port = ConfiguredServerPort::try_new(self.port).unwrap();
        let endpoint =
            LocalEndpoint::from_runtime_directory(self.runtime_directory(), port).unwrap();
        ServerAccess::new(endpoint, port, link).unwrap()
    }

    pub fn access(&self) -> ServerAccess {
        self.access_sharing(ServerLink::default())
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
        if std::thread::panicking() {
            eprintln!("--- the server's log ---\n{}", self.log_tail());
        }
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

/// Writes into `directory` an executable for each of [`STAND_INS`] that says it stands in and
/// fails as a missing command does.
fn write_stand_ins(directory: &Path) {
    std::fs::create_dir(directory).unwrap();
    for name in STAND_INS {
        write_executable(
            directory,
            name,
            &format!("#!/bin/sh\necho '{name}: a stand-in for this test server' >&2\nexit 127\n"),
        );
    }
}

fn log_path(root: &Path) -> PathBuf {
    root.join("server.log")
}

pub fn isolated_command(program: &Path, root: &Path, executables: &Path) -> Command {
    let directory = |name: &str| {
        let path = root.join(name);
        std::fs::create_dir_all(&path).unwrap();
        path
    };
    let runtime = directory("xdg-runtime");
    std::fs::set_permissions(&runtime, std::fs::Permissions::from_mode(0o700)).unwrap();
    let no_system_bus = format!("unix:path={}", runtime.join("no-system-bus").display());
    let path = std::env::join_paths(
        [executables.to_path_buf(), root.join("stand-ins")]
            .into_iter()
            .chain(SYSTEM_PATH.map(PathBuf::from)),
    )
    .unwrap();
    let mut command = Command::new(program);
    command
        .env_clear()
        .envs(std::env::vars_os().filter(|(name, _)| {
            name.to_str().is_some_and(|name| {
                INHERITED_VARIABLES.contains(&name)
                    || INHERITED_VARIABLE_PREFIXES
                        .iter()
                        .any(|prefix| name.starts_with(prefix))
            })
        }))
        .env("PATH", path)
        .env("HOME", directory("home"))
        .env("XDG_CONFIG_HOME", directory("xdg-config"))
        .env("XDG_DATA_HOME", directory("xdg-data"))
        .env("XDG_STATE_HOME", directory("xdg-state"))
        .env("XDG_CACHE_HOME", directory("xdg-cache"))
        .env("XDG_RUNTIME_DIR", runtime)
        .env("DBUS_SYSTEM_BUS_ADDRESS", no_system_bus)
        .env("TMUX_TMPDIR", directory("tmux-tmpdir"))
        .env("MIMUX_CONFIG", root.join("config.toml"))
        .env("MIMUX_RUNTIME_DIR", runtime_directory(root))
        .env("SHELL", "/bin/sh")
        .env("LANG", "C.UTF-8")
        .current_dir(root);
    command
}

fn spawn(root: &Path, executables: &Path, port: u16) -> Child {
    let log = File::options()
        .create(true)
        .append(true)
        .open(log_path(root))
        .unwrap();
    let program = Path::new(env!("CARGO_BIN_EXE_mimux-gui-test-server"));
    isolated_command(program, root, executables)
        .args(["--port", &port.to_string(), "--interface", "127.0.0.1"])
        .args(["--mux", "tmux", "--webtransport-port", "0"])
        .arg("--local-networks-file")
        .arg(executables.join(LOCAL_NETWORKS_FILE))
        .stdout(Stdio::piped())
        .stderr(log)
        .spawn()
        .unwrap()
}

/// Where the server in `root` keeps its local socket's directory.
fn runtime_directory(root: &Path) -> PathBuf {
    root.join("mimux-runtime")
}

fn migrate_data_home(data_home: &Path) {
    let directory = data_home.join("mimux");
    let _ = mimux_infra::connections::host_credential(&directory).unwrap();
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

/// Awaits `work`, failing the test when it takes longer than [`WAIT_MAX`], for an await that
/// a fault could otherwise leave pending until the test runner ends the test.
pub async fn within<T>(what: &str, work: impl Future<Output = T>) -> T {
    let finished = tokio::time::timeout(WAIT_MAX, work).await;
    assert!(
        finished.is_ok(),
        "{what} did not happen within {WAIT_MAX:?}"
    );
    finished.unwrap()
}

pub fn local(name: &str) -> HostSession {
    HostSession::local(SessionName::try_new(name.to_owned()).unwrap())
}

pub fn project(id: &str) -> ProjectId {
    ProjectId::try_new(id.to_owned()).unwrap()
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
        clipboard_write_bytes_max: ClipboardWriteLimit::default().bytes_max(),
    }
}

pub async fn start_tab(
    server: &Server,
    target: HostSession,
    visibility: TerminalVisibility,
) -> (TabTerminal, TabTerminalEvents) {
    start_tab_through(server.connector().await, target, visibility)
}

/// Starts a tab terminal that attaches through `connector`.
pub fn start_tab_through(
    connector: TerminalStreamConnector,
    target: HostSession,
    visibility: TerminalVisibility,
) -> (TabTerminal, TabTerminalEvents) {
    TabTerminal::start(
        &tokio::runtime::Handle::current(),
        connector,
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
    wait_until_screen(tab, &format!("showed {text:?}"), |screen| {
        screen.contains(text)
    })
    .await;
}

/// Waits until `accept` holds for the published frame's rows, as [`screen`] reads them.
pub async fn wait_until_screen(tab: &TabTerminal, what: &str, accept: impl Fn(&str) -> bool) {
    let mut updates = tab.frame_updates();
    let found = tokio::time::timeout(WAIT_MAX, async {
        loop {
            if accept(&screen(tab)) {
                return;
            }
            updates.changed().await.unwrap();
        }
    })
    .await;
    assert!(found.is_ok(), "the screen never {what}:\n{}", screen(tab));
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
    wait_until_file(path, &format!("contained {text:?}"), |contents| {
        contents.contains(text)
    })
    .await;
}

/// Waits until `path` exists and `accept` holds for its contents.
pub async fn wait_until_file(path: &Path, what: &str, accept: impl Fn(&str) -> bool) {
    let found = tokio::time::timeout(WAIT_MAX, async {
        while !std::fs::read_to_string(path).is_ok_and(|contents| accept(&contents)) {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    assert!(
        found.is_ok(),
        "{} never {what}:\n{}",
        path.display(),
        std::fs::read_to_string(path).unwrap_or_default()
    );
}
