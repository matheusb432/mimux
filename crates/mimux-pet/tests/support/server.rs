//! A Mimux server for one desktop, isolated to its directory, whose stub tmux shows a pane running
//! Claude Code in each of the sessions `garden`, `alpha`, `beta`, and `orchard`. Tests report
//! those panes' agents as Claude Code's hooks would, and add the projects that own sessions, and
//! the pet follows them like any server's.
//!
//! `just pet desktop` builds the server and names it in `MIMUX_TEST_SERVER`.

use std::{
    io::{BufRead as _, BufReader, Read as _},
    os::unix::fs::{MetadataExt as _, PermissionsExt as _},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use anyhow::Context as _;
use mimux_client::MimuxClient;
use mimux_models::{
    NewProject, ProjectId, ProjectMuxSessionName, ProjectName, ProjectPath,
    agents::{
        AgentConversationId, AgentEvent, AgentHarness, AgentReport, AgentTaskIds, AgentThreadKey,
        AgentTime,
    },
    connections::HostCredentialFile,
    terminal_activity::TerminalPaneId,
};
use mimux_wire::{agents::session_environment::AgentReportPanes, pb};

const STARTUP_WAIT_MAX: Duration = Duration::from_secs(20);
/// Each session's agent pane, as the stub lists them.
const AGENT_PANES: [(&str, u32); 4] = [("garden", 5), ("alpha", 6), ("beta", 7), ("orchard", 8)];
/// Lists the agents' panes and answers every other tmux command with nothing.
const TMUX_STUB: &str = r#"#!/bin/sh
case "$*" in
  -V) echo 'tmux 3.7c' ;;
  'list-sessions -F #{session_name}:#{session_attached}') printf 'garden:0\nalpha:0\nbeta:0\norchard:0\n' ;;
  *list-panes*) printf '%%5\tgarden\t1\tclaude\t\n%%6\talpha\t1\tclaude\t\n%%7\tbeta\t1\tclaude\t\n%%8\torchard\t1\tclaude\t\n' ;;
  *list-sessions*) printf 'garden\nalpha\nbeta\norchard\n' ;;
esac
"#;

pub struct MimuxServer {
    child: Child,
    port: u16,
    directory: PathBuf,
    tmux_socket: String,
    runtime: tokio::runtime::Runtime,
    client: MimuxClient,
}

impl Drop for MimuxServer {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl MimuxServer {
    /// Starts the server with its home, configuration, data, state, and runtime in `directory`,
    /// where the pet looks for them too.
    pub fn start(directory: &Path) -> anyhow::Result<Self> {
        Self::start_on(directory, 0)
    }

    /// Stops the server as its service manager does, with SIGTERM; `restart` brings it back.
    pub fn stop(&mut self) -> anyhow::Result<()> {
        let status = Command::new("kill")
            .arg(self.child.id().to_string())
            .status()?;
        anyhow::ensure!(status.success(), "could not stop the server");
        self.child.wait()?;
        Ok(())
    }

    /// Starts the server again on its port, with the data it kept in its directory.
    pub fn restart(&mut self) -> anyhow::Result<()> {
        *self = Self::start_on(&self.directory, self.port)?;
        Ok(())
    }

    /// Starts the server on `port`, or a free one for 0.
    fn start_on(directory: &Path, port: u16) -> anyhow::Result<Self> {
        let executable = std::env::var_os("MIMUX_TEST_SERVER")
            .map(PathBuf::from)
            .context("set MIMUX_TEST_SERVER to a mimux-server, as `just pet desktop` does")?;
        let bin = directory.join("server-bin");
        let tmux_directory = directory.join("tmux-tmpdir");
        let home = directory.join("home");
        for created in [&bin, &tmux_directory, &home] {
            std::fs::create_dir_all(created)?;
        }
        // The server refuses to start without this machine's name.
        let configuration = directory.join("mimux").join("config.toml");
        if !configuration.exists() {
            std::fs::create_dir_all(directory.join("mimux"))?;
            std::fs::write(&configuration, "[remote]\nname = \"test-host\"\n")?;
        }
        let tmux = bin.join("tmux");
        std::fs::write(&tmux, TMUX_STUB)?;
        std::fs::set_permissions(&tmux, std::fs::Permissions::from_mode(0o755))?;
        // The server reads whether Tailscale Serve maps it, which would reach this machine's
        // tailnet.
        let tailscale = bin.join("tailscale");
        std::fs::write(&tailscale, "#!/bin/sh\nexit 1\n")?;
        std::fs::set_permissions(&tailscale, std::fs::Permissions::from_mode(0o755))?;
        let inherited_path = std::env::var_os("PATH").unwrap_or_default();
        let path = std::env::join_paths(
            std::iter::once(bin).chain(std::env::split_paths(&inherited_path)),
        )?;
        let mut child = Command::new(executable)
            .env_clear()
            .env("PATH", path)
            .env("HOME", &home)
            .env("XDG_CONFIG_HOME", directory)
            .env("XDG_DATA_HOME", directory)
            .env("XDG_STATE_HOME", directory)
            .env("XDG_CACHE_HOME", directory)
            .env("XDG_RUNTIME_DIR", directory)
            .env(
                "DBUS_SYSTEM_BUS_ADDRESS",
                format!("unix:path={}", directory.join("no-system-bus").display()),
            )
            .env("TMUX_TMPDIR", &tmux_directory)
            .env("SHELL", "/bin/sh")
            .env("LANG", "C.UTF-8")
            .current_dir(directory)
            .args(["--port", &port.to_string(), "--interface", "127.0.0.1"])
            .args(["--mux", "tmux", "--webtransport-port", "0"])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .context("could not start mimux-server")?;
        let port = bound_port(&mut child)?;
        let tmux_socket = std::fs::canonicalize(&tmux_directory)?
            .join(format!("tmux-{}", std::fs::metadata(directory)?.uid()))
            .join("default")
            .to_string_lossy()
            .into_owned();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        let credential = read_credential(directory)?;
        let client = runtime.block_on(connect(port, &credential))?;
        Ok(Self {
            child,
            port,
            directory: directory.to_owned(),
            tmux_socket,
            runtime,
            client,
        })
    }

    /// Gives the real GUI a profile to open after the server returns.
    pub fn create_active_profile(&self) -> anyhow::Result<()> {
        self.runtime.block_on(async {
            let profile_id = self
                .client
                .profiles()
                .create_profile(pb::CreateProfileRequest {
                    profile_name: "Pet test".to_owned(),
                })
                .await?
                .into_inner()
                .profile_id;
            self.client
                .profiles()
                .set_active_profile(pb::SetActiveProfileRequest { profile_id })
                .await?;
            anyhow::Ok(())
        })
    }

    pub const fn port(&self) -> u16 {
        self.port
    }

    /// Reports `event` for the agent in `session`, whose conversation is `<session>-session`.
    pub fn report(&self, session: &str, event: AgentEvent) -> anyhow::Result<()> {
        let pane = AGENT_PANES
            .iter()
            .find(|(name, _)| *name == session)
            .map(|(_, pane)| *pane)
            .with_context(|| format!("the stub tmux runs no session {session}"))?;
        let micros = SystemTime::now().duration_since(UNIX_EPOCH)?.as_micros();
        let request = AgentReport {
            thread: AgentThreadKey {
                harness: AgentHarness::ClaudeCode,
                conversation: AgentConversationId::try_new(format!("{session}-session"))?,
            },
            pane: AgentReportPanes::tmux(self.tmux_socket.clone(), TerminalPaneId::new(pane)),
            observed_at: AgentTime::from_unix_micros(i64::try_from(micros)?),
            tasks: AgentTaskIds::default(),
            claude_home: None,
            working_directory: None,
            event,
        };
        self.runtime.block_on(async {
            self.client
                .agents()
                .report_agent_event(mimux_client::request(pb::ReportAgentEventRequest::from(
                    &request,
                )))
                .await
        })?;
        Ok(())
    }

    pub fn report_usage(&self, sampled_at: SystemTime) -> anyhow::Result<()> {
        let micros = sampled_at.duration_since(UNIX_EPOCH)?.as_micros();
        self.runtime.block_on(async {
            self.client
                .usage()
                .report_claude_usage(mimux_client::request(pb::ReportClaudeUsageRequest {
                    claude_home: None,
                    sampled_at_unix_micros: i64::try_from(micros)?,
                    five_hour: None,
                    seven_day: Some(pb::ClaudeUsageWindow {
                        used_percent: Some(37.0),
                        resets_at_unix_micros: None,
                    }),
                }))
                .await?;
            anyhow::Ok(())
        })
    }
}

impl MimuxServer {
    /// Adds the project `id`, named `display_name`, whose canonical session is `session`.
    pub fn create_project(
        &self,
        id: &str,
        display_name: &str,
        session: &str,
    ) -> anyhow::Result<()> {
        let directory = self.directory.join("projects").join(session);
        std::fs::create_dir_all(&directory)?;
        let project = NewProject::new(
            ProjectId::try_new(id.to_owned())?,
            ProjectName::try_new(display_name.to_owned())?,
            ProjectPath::try_new(directory)?,
            ProjectMuxSessionName::try_new(session.to_owned())?,
        );
        self.runtime.block_on(async {
            self.client
                .projects()
                .create_project(mimux_client::request(pb::CreateProjectRequest {
                    project: Some((&project).into()),
                    profile_id: None,
                }))
                .await
        })?;
        Ok(())
    }
}

fn read_credential(directory: &Path) -> anyhow::Result<String> {
    let path = directory.join("mimux").join(HostCredentialFile::NAME);
    let deadline = Instant::now() + STARTUP_WAIT_MAX;
    let mut file = loop {
        match std::fs::File::open(&path) {
            Ok(file) => break file,
            Err(_) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(20)),
            Err(error) => return Err(error).with_context(|| format!("reading {}", path.display())),
        }
    };
    let mode = file.metadata()?.mode();
    let mut contents = String::new();
    file.read_to_string(&mut contents)?;
    Ok(HostCredentialFile::decode(Some(mode), contents)?
        .expose()
        .to_owned())
}

async fn connect(port: u16, credential: &str) -> anyhow::Result<MimuxClient> {
    let authorization = format!("Bearer {credential}").parse()?;
    Ok(
        MimuxClient::connect_authenticated(format!("http://127.0.0.1:{port}"), authorization)
            .await?,
    )
}

/// Reads the listener the server reports on its first line, then keeps draining its output.
fn bound_port(child: &mut Child) -> anyhow::Result<u16> {
    let stdout = child.stdout.take().context("the server has no output")?;
    let (sender, receiver) = std::sync::mpsc::sync_channel(1);
    std::thread::spawn(move || {
        let mut reader = BufReader::new(stdout);
        let mut line = String::new();
        let _ = reader.by_ref().take(1024).read_line(&mut line);
        let _ = sender.send(line);
        let _ = std::io::copy(&mut reader, &mut std::io::sink());
    });
    let line = receiver.recv_timeout(STARTUP_WAIT_MAX)?;
    line.strip_prefix("mimux-server up: http://")
        .and_then(|rest| rest.split_whitespace().next())
        .and_then(|address| address.parse::<std::net::SocketAddr>().ok())
        .map(|address| address.port())
        .with_context(|| format!("the server reported no listener: {line:?}"))
}
