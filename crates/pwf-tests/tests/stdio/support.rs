use std::{
    fs,
    io::{BufRead as _, BufReader, Write as _},
    path::{Path, PathBuf},
    process::{Child, ChildStdin, ChildStdout, Command, Stdio},
    sync::mpsc::{self, Receiver, Sender},
    time::{Duration, Instant},
};

use anyhow::{Context as _, bail, ensure};
use serde_json::{Value, json};
use tempfile::TempDir;

const SERVER_READY_TIMEOUT: Duration = Duration::from_secs(5);
const RESPONSE_TIMEOUT: Duration = Duration::from_secs(20);

fn repository_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// Isolates pwf state and the server endpoint under one temporary directory.
pub struct Fixture {
    directory: TempDir,
    server: Option<Child>,
    binaries: PathBuf,
}

pub struct Project {
    pub source: PathBuf,
}

impl Fixture {
    pub fn with_server() -> anyhow::Result<Self> {
        Self::with_binaries(repository_root().join("target/release"))
    }

    pub fn with_binaries(binaries: PathBuf) -> anyhow::Result<Self> {
        let mut fixture = Self {
            directory: tempfile::tempdir()?,
            server: None,
            binaries,
        };
        // The server creates `runtime` itself with private permissions.
        for directory in ["home/.config", "xdg-state", "xdg-data"] {
            fs::create_dir_all(fixture.path(directory))?;
        }
        fixture.start_server()?;
        Ok(fixture)
    }

    pub fn start_server(&mut self) -> anyhow::Result<()> {
        ensure!(self.server.is_none(), "pwf-server is already running");
        let log = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.path("pwf-server.stderr.log"))?;
        let mut command = Command::new(self.binary("pwf-test-server"));
        self.configure(&mut command);
        self.server = Some(
            command
                .env("RUST_LOG", "warn")
                .stdout(Stdio::null())
                .stderr(Stdio::from(log))
                .spawn()?,
        );
        self.wait_until_ready()
    }

    #[cfg(unix)]
    pub fn stop_server(&mut self) -> anyhow::Result<()> {
        let server = self.server.as_mut().context("no server was started")?;
        let status = Command::new("kill")
            .args(["-TERM", &server.id().to_string()])
            .status()?;
        ensure!(status.success(), "could not terminate pwf-server");
        let deadline = Instant::now() + SERVER_READY_TIMEOUT;
        loop {
            if let Some(status) = server.try_wait()? {
                ensure!(status.success(), "pwf-server shutdown failed: {status}");
                self.server = None;
                return Ok(());
            }
            ensure!(Instant::now() < deadline, "pwf-server did not shut down");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    pub fn crash_server(&mut self) -> anyhow::Result<()> {
        let server = self.server.as_mut().context("no server was started")?;
        server.kill()?;
        server.wait()?;
        self.server = None;
        Ok(())
    }

    pub fn path(&self, relative: &str) -> PathBuf {
        self.directory.path().join(relative)
    }

    fn binary(&self, name: &str) -> PathBuf {
        self.binaries
            .join(format!("{name}{}", std::env::consts::EXE_SUFFIX))
    }

    fn configure(&self, command: &mut Command) {
        command
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("PWF_TEST_DATABASE_PATH", self.path("projects.sqlite3"))
            .env("MIMUX_RUNTIME_DIR", self.path("runtime"))
            .env(
                "MIMUX_PORT",
                mimux_local_transport::ConfiguredServerPort::DEFAULT.to_string(),
            )
            .env("HOME", self.path("home"))
            .env("USERPROFILE", self.path("home"))
            .env("XDG_CONFIG_HOME", self.path("home/.config"))
            .env("XDG_STATE_HOME", self.path("xdg-state"))
            .env("XDG_DATA_HOME", self.path("xdg-data"))
            .env("NO_COLOR", "1");
    }

    fn wait_until_ready(&mut self) -> anyhow::Result<()> {
        let deadline = Instant::now() + SERVER_READY_TIMEOUT;
        loop {
            let server = self.server.as_mut().context("no server was started")?;
            if let Some(status) = server.try_wait()? {
                bail!("pwf-server exited with {status}: {}", self.server_log());
            }
            let mut probe = Command::new(self.binary("pwf"));
            self.configure(&mut probe);
            let ready = probe
                .args(["project", "ls"])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .is_ok_and(|status| status.success());
            if ready {
                return Ok(());
            }
            if Instant::now() >= deadline {
                bail!("pwf-server did not become ready: {}", self.server_log());
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn server_log(&self) -> String {
        fs::read_to_string(self.path("pwf-server.stderr.log")).unwrap_or_default()
    }

    pub fn pwf(&self, arguments: &[&str]) -> anyhow::Result<String> {
        let mut command = Command::new(self.binary("pwf"));
        self.configure(&mut command);
        let output = command.args(arguments).output()?;
        ensure!(
            output.status.success(),
            "pwf {arguments:?} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        Ok(String::from_utf8(output.stdout)?)
    }

    /// Registers a directory project with a task folder and a source directory.
    pub fn add_project(&self, id: &'static str, title: &str) -> anyhow::Result<Project> {
        let tasks = self.path("tasks").join(title);
        let source = self.path("src").join(title);
        fs::create_dir_all(&tasks)?;
        fs::create_dir_all(&source)?;
        let payload = json!({
            "id": id,
            "title": title,
            "source": {"value": source},
            "tasks": {"kind": "directory", "path": tasks},
        });
        self.pwf(&[
            "project",
            "add",
            "--kind",
            "directory",
            &payload.to_string(),
        ])?;
        Ok(Project { source })
    }

    /// Starts `pwf-mcp` in `directory` and completes the MCP handshake.
    pub fn mcp(&self, directory: &Path) -> anyhow::Result<McpSession> {
        self.mcp_with(directory, &[])
    }

    /// Like [`Self::mcp`], with extra environment variables for the child.
    pub fn mcp_with(
        &self,
        directory: &Path,
        environment: &[(&str, &std::ffi::OsStr)],
    ) -> anyhow::Result<McpSession> {
        self.mcp_as("contract-test", directory, environment)
    }

    /// Like [`Self::mcp_with`], introducing the client as `client_name`.
    pub fn mcp_as(
        &self,
        client_name: &str,
        directory: &Path,
        environment: &[(&str, &std::ffi::OsStr)],
    ) -> anyhow::Result<McpSession> {
        let mut command = Command::new(self.binary("pwf-mcp"));
        self.configure(&mut command);
        let mut child = command
            .envs(environment.iter().copied())
            .current_dir(directory)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()?;
        let stdin = child.stdin.take().context("pwf-mcp stdin")?;
        let stdout = child.stdout.take().context("pwf-mcp stdout")?;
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
}

fn forward_lines(stdout: ChildStdout, sender: &Sender<String>) {
    for line in BufReader::new(stdout).lines() {
        let Ok(line) = line else { break };
        if sender.send(line).is_err() {
            break;
        }
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        if let Some(server) = self.server.as_mut() {
            let _ = server.kill();
            let _ = server.wait();
        }
    }
}

/// One `pwf-mcp` child speaking newline-delimited JSON-RPC.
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
    #[cfg(unix)]
    pub fn begin_request(&mut self, method: &str, params: &Value) -> anyhow::Result<u64> {
        self.next_id += 1;
        let id = self.next_id;
        self.send(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}))?;
        Ok(id)
    }

    #[cfg(unix)]
    pub fn cancel_request(&mut self, id: u64) -> anyhow::Result<()> {
        self.send(&json!({
            "jsonrpc": "2.0", "method": "notifications/cancelled",
            "params": {"requestId": id, "reason": "contract cancellation"}
        }))?;
        self.request("ping", &json!({}))?;
        Ok(())
    }

    #[cfg(unix)]
    pub fn suspend(&self) -> anyhow::Result<()> {
        self.signal("-STOP")
    }

    #[cfg(unix)]
    pub fn resume(&self) -> anyhow::Result<()> {
        self.signal("-CONT")
    }

    #[cfg(unix)]
    fn signal(&self, signal: &str) -> anyhow::Result<()> {
        let status = Command::new("kill")
            .args([signal, &self.child.id().to_string()])
            .status()?;
        ensure!(status.success(), "could not send {signal} to pwf-mcp");
        Ok(())
    }

    pub fn request(&mut self, method: &str, params: &Value) -> anyhow::Result<Value> {
        self.request_sample(method, params)
            .map(|(result, _, _)| result)
    }

    /// Times a complete request through stdout capture, excluding response parsing.
    pub fn request_sample(
        &mut self,
        method: &str,
        params: &Value,
    ) -> anyhow::Result<(Value, Duration, usize)> {
        self.next_id += 1;
        let id = self.next_id;
        let message =
            json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}).to_string();
        let started = Instant::now();
        self.send_line(&message)?;
        let deadline = Instant::now() + RESPONSE_TIMEOUT;
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            let line = self
                .messages
                .recv_timeout(remaining)
                .with_context(|| format!("no response to {method}"))?;
            let elapsed = started.elapsed();
            let response_bytes = line.len() + 1;
            let message: Value = serde_json::from_str(&line)
                .with_context(|| format!("stdout carried a non-JSON line: {line}"))?;
            if message["id"] == json!(id) {
                ensure!(message.get("error").is_none(), "{method} failed: {message}");
                return Ok((message["result"].clone(), elapsed, response_bytes));
            }
        }
    }

    pub fn notify(&mut self, method: &str) -> anyhow::Result<()> {
        self.send(&json!({"jsonrpc": "2.0", "method": method}))
    }

    fn send(&mut self, message: &Value) -> anyhow::Result<()> {
        self.send_line(&message.to_string())
    }

    fn send_line(&mut self, message: &str) -> anyhow::Result<()> {
        let stdin = self.stdin.as_mut().context("pwf-mcp stdin is closed")?;
        writeln!(stdin, "{message}")?;
        stdin.flush()?;
        Ok(())
    }

    pub fn call(&mut self, tool: &str, arguments: &Value) -> anyhow::Result<ToolOutcome> {
        self.call_with_meta(tool, arguments, &json!({}))
    }

    /// Like [`Self::call`], with request metadata such as the Codex thread a call comes from.
    pub fn call_with_meta(
        &mut self,
        tool: &str,
        arguments: &Value,
        meta: &Value,
    ) -> anyhow::Result<ToolOutcome> {
        let result = self.request(
            "tools/call",
            &json!({"name": tool, "arguments": arguments, "_meta": meta}),
        )?;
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
    pub fn ok(&mut self, tool: &str, arguments: &Value) -> anyhow::Result<String> {
        let outcome = self.call(tool, arguments)?;
        ensure!(!outcome.is_error, "{tool} failed: {}", outcome.text);
        Ok(outcome.text)
    }
}

impl McpSession {
    /// Closes stdin, as an agent does when its session ends, and waits for the child to exit.
    pub fn close(mut self) -> anyhow::Result<()> {
        drop(self.stdin.take());
        let deadline = Instant::now() + RESPONSE_TIMEOUT;
        while self.child.try_wait()?.is_none() {
            ensure!(
                Instant::now() < deadline,
                "pwf-mcp did not exit after stdin closed"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
        Ok(())
    }
}

impl Drop for McpSession {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
