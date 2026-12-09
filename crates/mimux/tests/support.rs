//! Drives `mimux` and `mimux mcp` over stdio, alone or beside an isolated mimux-server, with an
//! environment built from scratch so no process reaches the user's server, tmux, session bus, or
//! tailnet.

use std::{
    error::Error,
    fs,
    io::{BufRead as _, BufReader, Read as _, Write as _},
    net::TcpListener,
    os::unix::fs::{MetadataExt as _, PermissionsExt as _},
    path::{Path, PathBuf},
    process::{Child, ChildStdin, ChildStdout, Command, Output, Stdio},
    sync::mpsc::{self, Receiver, Sender},
    time::{Duration, Instant},
};

use serde_json::{Value, json};

pub type TestResult<T = ()> = Result<T, Box<dyn Error>>;

const SERVER_READY_TIMEOUT: Duration = Duration::from_secs(15);
const RESPONSE_TIMEOUT: Duration = Duration::from_secs(30);
/// Bounds the server's ready line, so a misbehaving child cannot fill memory.
const READY_LINE_BYTES_MAX: u64 = 1024;

/// Isolates configuration, data, state, runtime, tmux, and the session bus under one directory,
/// with its own `bin` first on every child's `PATH` for stand-ins of external programs.
pub struct Fixture {
    directory: tempfile::TempDir,
}

/// A mimux-server child on the tmux lifecycle whose tmux server listens on the fixture's own
/// socket. Dropping it kills that tmux server through its socket alone, then mimux-server.
pub struct TmuxServer {
    pub server: RunningServer,
    tmux: PathBuf,
    socket: PathBuf,
}

impl Drop for TmuxServer {
    fn drop(&mut self) {
        let _ = Command::new(&self.tmux)
            .arg("-S")
            .arg(&self.socket)
            .arg("kill-server")
            .env_remove("TMUX")
            .output();
    }
}

/// A child process the test owns, killed and reaped on drop.
pub struct OwnedChild(pub Child);

impl OwnedChild {
    pub fn is_running(&mut self) -> TestResult<bool> {
        Ok(self.0.try_wait()?.is_none())
    }

    /// Waits for the child to exit within `wait_max`, then returns its output.
    pub fn output_within(&mut self, wait_max: Duration) -> TestResult<Output> {
        let status = eventually(wait_max, || Ok(self.0.try_wait()?))?;
        let mut stdout = Vec::new();
        if let Some(mut pipe) = self.0.stdout.take() {
            pipe.read_to_end(&mut stdout)?;
        }
        let mut stderr = Vec::new();
        if let Some(mut pipe) = self.0.stderr.take() {
            pipe.read_to_end(&mut stderr)?;
        }
        Ok(Output {
            status,
            stdout,
            stderr,
        })
    }
}

impl Drop for OwnedChild {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// A mimux-server child on its own port, killed on drop.
pub struct RunningServer {
    child: Child,
    pub port: u16,
}

impl Drop for RunningServer {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Fixture {
    pub fn new() -> TestResult<Self> {
        let fixture = Self {
            directory: tempfile::tempdir()?,
        };
        for directory in [
            "bin",
            "home",
            "xdg-config/mimux",
            "xdg-data",
            "xdg-state",
            "xdg-cache",
            "tmux-tmpdir",
        ] {
            fs::create_dir_all(fixture.path(directory))?;
        }
        let runtime = fixture.path("xdg-runtime");
        fs::create_dir_all(&runtime)?;
        fs::set_permissions(&runtime, fs::Permissions::from_mode(0o700))?;
        // The server refuses to start without naming its machine.
        fs::write(fixture.configuration(), "[remote]\nname = \"test-host\"\n")?;
        fixture.install("tailscale", "exit 1\n")?;
        Ok(fixture)
    }

    pub fn path(&self, relative: &str) -> PathBuf {
        self.directory.path().join(relative)
    }

    fn configuration(&self) -> PathBuf {
        self.path("xdg-config/mimux/config.toml")
    }

    /// The installed server's log under this fixture's state home.
    pub fn log_path(&self) -> PathBuf {
        self.path("xdg-state/mimux/logs/mimux-server.jsonl")
    }

    fn command(&self, executable: &str) -> Command {
        let inherited = std::env::var_os("PATH").unwrap_or_default();
        let path = std::env::join_paths(
            std::iter::once(self.path("bin")).chain(std::env::split_paths(&inherited)),
        )
        .unwrap_or(inherited);
        let mut command = Command::new(executable);
        command
            .env_clear()
            .env("PATH", path)
            .env("HOME", self.path("home"))
            .env("XDG_CONFIG_HOME", self.path("xdg-config"))
            .env("XDG_DATA_HOME", self.path("xdg-data"))
            .env("XDG_STATE_HOME", self.path("xdg-state"))
            .env("XDG_CACHE_HOME", self.path("xdg-cache"))
            .env("XDG_RUNTIME_DIR", self.path("xdg-runtime"))
            .env("TMUX_TMPDIR", self.path("tmux-tmpdir"))
            .env(
                "DBUS_SESSION_BUS_ADDRESS",
                format!("unix:path={}", self.path("no-session-bus").display()),
            )
            .env(
                "DBUS_SYSTEM_BUS_ADDRESS",
                format!("unix:path={}", self.path("no-system-bus").display()),
            )
            .env("MIMUX_CONFIG", self.configuration())
            .env("MIMUX_DATABASE_PATH", self.path("xdg-data/mimux/mimux.db"))
            .env("SHELL", "/bin/sh")
            .env("LANG", "C.UTF-8")
            .env("NO_COLOR", "1")
            .current_dir(self.directory.path());
        command
    }

    pub fn start_server(&self) -> TestResult<RunningServer> {
        self.spawn_server(&[])
    }

    /// Starts mimux-server on the tmux lifecycle with the fixture's own tmux socket, or returns
    /// `None` when tmux is not installed. Its tmux reads no configuration, and a stand-in
    /// `systemd-run` starts tmux in place rather than under the user's service manager.
    pub fn start_tmux_server(&self) -> TestResult<Option<TmuxServer>> {
        let path = std::env::var_os("PATH").unwrap_or_default();
        let Some(tmux) = std::env::split_paths(&path)
            .map(|directory| directory.join("tmux"))
            .find(|candidate| candidate.is_file())
        else {
            eprintln!("skipping: tmux is not installed");
            return Ok(None);
        };
        self.install(
            "tmux",
            &format!("exec '{}' -f /dev/null \"$@\"\n", tmux.display()),
        )?;
        self.install_systemd_run()?;
        // Panes run `sh` as a login shell, whose default prompt differs between dash and bash.
        fs::write(self.path("home/.profile"), "PS1='$ '\n")?;
        let user = fs::metadata(self.directory.path())?.uid();
        let socket = self.path(&format!("tmux-tmpdir/tmux-{user}/default"));
        Ok(Some(TmuxServer {
            server: self.spawn_server(&["--mux", "tmux"])?,
            tmux,
            socket,
        }))
    }

    /// Starts mimux-server on the tmux lifecycle with a stand-in tmux that prints `layout` for
    /// the resource monitors' pane and client listing and nothing for every other query.
    pub fn start_stub_tmux_server(&self, layout: &str) -> TestResult<RunningServer> {
        self.install(
            "tmux",
            &format!("case \"$*\" in *list-clients*) printf '%s' '{layout}' ;; esac\n"),
        )?;
        self.install_systemd_run()?;
        self.spawn_server(&["--mux", "tmux"])
    }

    /// A stand-in `systemd-run` that runs its command in place rather than under the user's
    /// service manager.
    fn install_systemd_run(&self) -> TestResult {
        self.install(
            "systemd-run",
            "while [ \"$1\" != -- ]; do shift; done\nshift\nexec \"$@\"\n",
        )
    }

    /// Puts an executable shell script named `name` in the fixture's `bin`.
    pub fn install(&self, name: &str, script: &str) -> TestResult {
        let path = self.path("bin").join(name);
        fs::write(&path, format!("#!/bin/sh\n{script}"))?;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755))?;
        Ok(())
    }

    /// Starts mimux-server following the logind on the bus at `system_bus`.
    pub fn start_server_on_system_bus(&self, system_bus: &str) -> TestResult<RunningServer> {
        Self::spawn(
            self.server_command()
                .env("DBUS_SYSTEM_BUS_ADDRESS", system_bus),
        )
    }

    /// An `ssh` that runs its remote command here, as it would run logged in to this fixture's box
    /// whose server listens on `port`.
    pub fn ssh_login(&self, port: u16) -> TestResult<String> {
        let environment = self.command("").get_envs().fold(
            format!("'MIMUX_PORT={port}'"),
            |environment, (name, value)| {
                let value = value.unwrap_or_default().display();
                format!("{environment} '{}={value}'", name.display())
            },
        );
        let mimux = self.path("bin/mimux");
        if !mimux.exists() {
            std::os::unix::fs::symlink(env!("CARGO_BIN_EXE_mimux"), &mimux)?;
        }
        Ok(format!(
            "for argument; do remote=$argument; done\nexec env -i {environment} sh -c \"$remote\"\n"
        ))
    }

    fn server_command(&self) -> Command {
        self.command(env!("CARGO_BIN_EXE_mimux-server"))
    }

    fn spawn_server(&self, arguments: &[&str]) -> TestResult<RunningServer> {
        Self::spawn(self.server_command().args(arguments))
    }

    fn spawn(command: &mut Command) -> TestResult<RunningServer> {
        let child = command
            .args(["--port", "0"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let mut server = RunningServer { child, port: 0 };
        let stdout = server
            .child
            .stdout
            .take()
            .ok_or("server stdout is absent")?;
        let (sender, receiver) = mpsc::sync_channel(1);
        std::thread::spawn(move || {
            let mut reader = BufReader::new(stdout);
            let mut line = String::new();
            let read = reader
                .by_ref()
                .take(READY_LINE_BYTES_MAX)
                .read_line(&mut line)
                .map(|_| line);
            let _ = sender.send(read);
            let _ = std::io::copy(&mut reader, &mut std::io::sink());
        });
        let line = receiver.recv_timeout(SERVER_READY_TIMEOUT)??;
        let address: std::net::SocketAddr = line
            .strip_prefix("mimux-server up: http://")
            .and_then(|line| line.split_whitespace().next())
            .ok_or_else(|| format!("unexpected server startup line: {line}"))?
            .parse()?;
        server.port = address.port();
        Ok(server)
    }

    /// Runs the CLI against the fixture's server on `port`.
    pub fn mimux(&self, port: u16, arguments: &[&str]) -> TestResult<Output> {
        Ok(self
            .command(env!("CARGO_BIN_EXE_mimux"))
            .args(["--port", &port.to_string()])
            .args(arguments)
            .output()?)
    }

    /// Starts the CLI against the fixture's server on `port` with its output piped, for a command
    /// that runs until something happens.
    pub fn spawn_mimux(&self, port: u16, arguments: &[&str]) -> TestResult<OwnedChild> {
        Ok(OwnedChild(
            self.command(env!("CARGO_BIN_EXE_mimux"))
                .args(["--port", &port.to_string()])
                .args(arguments)
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()?,
        ))
    }

    /// Runs the CLI against `tmux`'s server as a process in `pane` of it would, which tmux tells
    /// through `TMUX` and `TMUX_PANE`, with `input` on its standard input.
    pub fn mimux_in_pane(
        &self,
        tmux: &TmuxServer,
        pane: &str,
        arguments: &[&str],
        input: &[u8],
    ) -> TestResult<Output> {
        let socket = format!("{},1,0", tmux.socket.display());
        let mut child = self
            .command(env!("CARGO_BIN_EXE_mimux"))
            .args(["--port", &tmux.server.port.to_string()])
            .args(arguments)
            .env("TMUX", socket)
            .env("TMUX_PANE", pane)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        child
            .stdin
            .take()
            .ok_or("the CLI has no stdin")?
            .write_all(input)?;
        Ok(child.wait_with_output()?)
    }

    /// Starts `mimux --port <port> mcp` and completes the MCP handshake as `client_name`.
    pub fn mcp(&self, port: u16, client_name: &str) -> TestResult<McpSession> {
        self.spawn_mcp(port, client_name, &[])
    }

    /// Starts `mimux mcp` as an agent in `pane` of `tmux`'s server would, which tmux tells
    /// through `TMUX` and `TMUX_PANE`.
    pub fn mcp_in_pane(
        &self,
        tmux: &TmuxServer,
        pane: &str,
        client_name: &str,
    ) -> TestResult<McpSession> {
        let socket = format!("{},1,0", tmux.socket.display());
        self.spawn_mcp(
            tmux.server.port,
            client_name,
            &[("TMUX", socket.as_str()), ("TMUX_PANE", pane)],
        )
    }

    fn spawn_mcp(
        &self,
        port: u16,
        client_name: &str,
        environment: &[(&str, &str)],
    ) -> TestResult<McpSession> {
        let mut child = self
            .command(env!("CARGO_BIN_EXE_mimux"))
            .args(["--port", &port.to_string(), "mcp"])
            .envs(environment.iter().copied())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()?;
        let stdin = child.stdin.take().ok_or("mimux mcp has no stdin")?;
        let stdout = child.stdout.take().ok_or("mimux mcp has no stdout")?;
        let (sender, messages) = mpsc::channel();
        std::thread::spawn(move || forward_lines(stdout, &sender));
        let mut session = McpSession {
            child,
            stdin: Some(stdin),
            messages,
            next_id: 0,
            initialize: Value::Null,
        };
        session.initialize = session.request(
            "initialize",
            &json!({
                "protocolVersion": "2025-06-18",
                "capabilities": {},
                "clientInfo": {"name": client_name, "version": "1.0.0"},
            }),
        )?;
        session.notify("notifications/initialized")?;
        Ok(session)
    }

    /// Makes the workspace's first profile active, holding `project`.
    pub fn activate_profile_with(&self, port: u16, project: &str) -> TestResult {
        let profile = self.mimux(port, &["profile", "ensure-active", "--json"])?;
        let profile: Value = serde_json::from_slice(&profile.stdout)?;
        let id = profile["id"]
            .as_i64()
            .ok_or("profile ensure-active omitted its ID")?
            .to_string();
        let added = self.mimux(port, &["profile", "projects", "add", &id, project])?;
        if !added.status.success() {
            return Err(format!(
                "profile projects add failed: {}",
                String::from_utf8_lossy(&added.stderr)
            )
            .into());
        }
        Ok(())
    }

    /// Adds a project whose directory exists under the fixture.
    pub fn add_project(&self, port: u16, id: &str, name: &str) -> TestResult<PathBuf> {
        let directory = self.path(&format!("projects/{}", name.to_lowercase()));
        fs::create_dir_all(&directory)?;
        let payload = json!({
            "id": id,
            "display_name": name,
            "directory": directory,
            "mux_session_name": name.to_lowercase(),
        });
        let output = self.mimux(port, &["project", "add", &payload.to_string()])?;
        if !output.status.success() {
            return Err(format!(
                "project add failed: {}",
                String::from_utf8_lossy(&output.stderr)
            )
            .into());
        }
        Ok(directory)
    }
}

/// Polls `check` until it returns a value, failing once `wait_max` passes.
pub fn eventually<T>(
    wait_max: Duration,
    mut check: impl FnMut() -> TestResult<Option<T>>,
) -> TestResult<T> {
    let deadline = Instant::now() + wait_max;
    loop {
        if let Some(value) = check()? {
            return Ok(value);
        }
        if Instant::now() >= deadline {
            return Err("the expected state did not arrive in time".into());
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// The path of the CLI under test, which stand-ins run to report as hooks do.
pub fn mimux_executable() -> &'static Path {
    Path::new(env!("CARGO_BIN_EXE_mimux"))
}

/// A loopback port nothing listens on once this returns.
pub fn unused_port() -> TestResult<u16> {
    Ok(TcpListener::bind("127.0.0.1:0")?.local_addr()?.port())
}

fn forward_lines(stdout: ChildStdout, sender: &Sender<String>) {
    for line in BufReader::new(stdout).lines() {
        let Ok(line) = line else { break };
        if sender.send(line).is_err() {
            break;
        }
    }
}

/// One `mimux mcp` child speaking newline-delimited JSON-RPC.
pub struct McpSession {
    child: Child,
    stdin: Option<ChildStdin>,
    messages: Receiver<String>,
    next_id: u64,
    pub initialize: Value,
}

/// The text of one tool result and whether the server flagged it as an error.
#[derive(Debug)]
pub struct ToolOutcome {
    pub text: String,
    pub is_error: bool,
}

impl McpSession {
    pub fn request(&mut self, method: &str, params: &Value) -> TestResult<Value> {
        self.next_id += 1;
        let id = self.next_id;
        self.send(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}))?;
        let message = loop {
            let line = self
                .messages
                .recv_timeout(RESPONSE_TIMEOUT)
                .map_err(|_| format!("no response to {method}"))?;
            let message: Value = serde_json::from_str(&line)
                .map_err(|_| format!("stdout carried a non-JSON line: {line}"))?;
            if message["id"] == json!(id) {
                break message;
            }
        };
        if message.get("error").is_some() {
            return Err(format!("{method} failed: {message}").into());
        }
        Ok(message["result"].clone())
    }

    fn notify(&mut self, method: &str) -> TestResult {
        self.send(&json!({"jsonrpc": "2.0", "method": method}))
    }

    fn send(&mut self, message: &Value) -> TestResult {
        let stdin = self.stdin.as_mut().ok_or("mimux mcp stdin is closed")?;
        writeln!(stdin, "{message}")?;
        stdin.flush()?;
        Ok(())
    }

    pub fn call(&mut self, tool: &str, arguments: &Value) -> TestResult<ToolOutcome> {
        let result = self.request("tools/call", &json!({"name": tool, "arguments": arguments}))?;
        let text = result["content"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|block| block["text"].as_str())
            .collect::<Vec<_>>()
            .join("\n");
        Ok(ToolOutcome {
            text,
            is_error: result["isError"].as_bool().unwrap_or(false),
        })
    }

    /// Calls a tool that must succeed and returns its text.
    pub fn ok(&mut self, tool: &str, arguments: &Value) -> TestResult<String> {
        let outcome = self.call(tool, arguments)?;
        if outcome.is_error {
            return Err(format!("{tool} failed: {}", outcome.text).into());
        }
        Ok(outcome.text)
    }

    /// Closes stdin, as an agent does when its session ends, and waits for the child to exit.
    pub fn close(mut self) -> TestResult<std::process::ExitStatus> {
        drop(self.stdin.take());
        let deadline = Instant::now() + RESPONSE_TIMEOUT;
        loop {
            if let Some(status) = self.child.try_wait()? {
                return Ok(status);
            }
            if Instant::now() >= deadline {
                return Err("mimux mcp did not exit after stdin closed".into());
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

impl Drop for McpSession {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
