#![allow(clippy::unwrap_used, reason = "unwrap can be used in test setup")]

use std::{
    ffi::OsString,
    io::{BufRead as _, BufReader, Read as _},
    net::{SocketAddr, TcpStream},
    path::{Path, PathBuf},
    process::{Child, Command},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

/// Inherited variables that select tools, run the platform, or collect coverage without naming
/// user state.
#[cfg(unix)]
const INHERITED_VARIABLES: &[&str] = &["PATH", "RUST_BACKTRACE"];
#[cfg(windows)]
const INHERITED_VARIABLES: &[&str] = &[
    "PATH",
    "PATHEXT",
    "RUST_BACKTRACE",
    "SystemRoot",
    "SystemDrive",
    "windir",
    "ComSpec",
    "TEMP",
    "TMP",
];
const INHERITED_VARIABLE_PREFIXES: [&str; 2] = ["LLVM_", "CARGO_LLVM_COV"];

/// Prepares the test's own server binary, as [`isolated_command`] does.
pub fn server_command(root: &Path, executables: &[&Path]) -> Command {
    isolated_command(
        Path::new(env!("CARGO_BIN_EXE_mimux-dev")),
        root,
        executables,
    )
}

/// The name each test server's configuration gives its machine, as `[remote] name`.
pub const HOST_NAME: &str = "test-host";

/// Prepares `program` to run in `root` with an environment built from scratch, so it can reach
/// no user state through the environment: its home, configuration, data, state, cache, runtime,
/// local socket, and tmux directories live under `root`, and `PATH` searches `executables` before
/// the inherited tool path. On Unix, a `tailscale` that fails at once comes after `executables`, so
/// a test that gives no stand-in of its own never reads this machine's tailnet. Windows resolves
/// known folders without the environment, so servers there stay hermetic only through `--hermetic`.
/// `MIMUX_CONFIG` names a configuration that names the machine [`HOST_NAME`], unless the test wrote
/// its own there first; a test that names its own configuration must name the machine too.
pub fn isolated_command(program: &Path, root: &Path, executables: &[&Path]) -> Command {
    let directory = |name: &str| {
        let path = root.join(name);
        std::fs::create_dir_all(&path).unwrap();
        path
    };
    let configuration = directory("xdg-config").join("mimux").join("config.toml");
    if !configuration.exists() {
        std::fs::create_dir_all(configuration.parent().unwrap()).unwrap();
        std::fs::write(
            &configuration,
            format!("[remote]\nname = \"{HOST_NAME}\"\n"),
        )
        .unwrap();
    }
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
        .env(
            "PATH",
            search_path(&[executables, &[&tool_stand_ins(root)]].concat()),
        )
        .env("HOME", directory("home"))
        .env("XDG_CONFIG_HOME", directory("xdg-config"))
        .env("XDG_DATA_HOME", directory("xdg-data"))
        .env("XDG_STATE_HOME", directory("xdg-state"))
        .env("XDG_CACHE_HOME", directory("xdg-cache"))
        .env("TMUX_TMPDIR", directory("tmux-tmpdir"))
        .env("MIMUX_CONFIG", configuration)
        .env("MIMUX_RUNTIME_DIR", runtime_directory(root))
        .current_dir(root);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;

        let runtime = directory("xdg-runtime");
        std::fs::set_permissions(&runtime, std::fs::Permissions::from_mode(0o700)).unwrap();
        let no_system_bus = format!("unix:path={}", runtime.join("no-system-bus").display());
        command
            .env("XDG_RUNTIME_DIR", runtime)
            .env("DBUS_SYSTEM_BUS_ADDRESS", no_system_bus)
            .env("SHELL", "/bin/sh")
            .env("LANG", "C.UTF-8");
    }
    #[cfg(windows)]
    command
        .env("USERPROFILE", directory("home"))
        .env("APPDATA", directory("appdata-roaming"))
        .env("LOCALAPPDATA", directory("appdata-local"));
    command
}

/// A configuration of `tables`, which start with a table header, that names the machine
/// [`HOST_NAME`].
pub fn named_config(tables: &str) -> String {
    format!("[remote]\nname = \"{HOST_NAME}\"\n\n{tables}")
}

/// Executables that stand in for tools that would read this machine's state, under `root`.
fn tool_stand_ins(root: &Path) -> PathBuf {
    let directory = root.join("tool-stand-ins");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;

        std::fs::create_dir_all(&directory).unwrap();
        let tailscale = directory.join("tailscale");
        std::fs::write(
            &tailscale,
            "#!/bin/sh
echo 'this test gives no tailscale stand-in' >&2
exit 1
",
        )
        .unwrap();
        std::fs::set_permissions(&tailscale, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    directory
}

fn search_path(executables: &[&Path]) -> OsString {
    let inherited = std::env::var_os("PATH").unwrap_or_default();
    let directories = executables
        .iter()
        .map(|directory| directory.to_path_buf())
        .chain(std::env::split_paths(&inherited))
        .collect::<Vec<PathBuf>>();
    std::env::join_paths(directories).unwrap()
}

/// Migrates the isolated data home before a process-boundary server test starts.
pub fn migrate_data_home(data_home: &Path) {
    let directory = data_home.join("mimux");
    let _ = mimux_infra::connections::host_credential(&directory).unwrap();
    std::fs::write(
        directory.join(mimux_models::connections::HostCredentialFile::NAME),
        test_credential(),
    )
    .unwrap();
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

/// Registers project `project` in the tasks module of the migrated data home, keeping its tasks
/// in `tasks`, where each `(task ID, title)` becomes an active task file.
pub fn seed_tasks(data_home: &Path, project: &str, tasks: &Path, entries: &[(&str, &str)]) {
    std::fs::create_dir_all(tasks).unwrap();
    for (id, title) in entries {
        std::fs::write(
            tasks.join(format!("{id}.md")),
            format!(
                "---\nid: {id}\nstatus: active\ntitle: \"{title}\"\ncreated_at: 2026-03-04T10:00:00-03:00\n---\n\nGoals\n"
            ),
        )
        .unwrap();
    }
    let database_path = mimux_infra::db::database_path_in(data_home);
    let project = project.to_owned();
    let tasks = tasks.to_string_lossy().into_owned();
    std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async move {
            let pool = mimux_infra::db::build_migration_pool(&database_path)
                .await
                .unwrap();
            // Core's project list holds the project, and the tasks module its settings.
            sqlx::query(
                "INSERT OR IGNORE INTO project (project_id, display_name, directory, mux_session_name) \
                 VALUES (?1, lower(?1), ?2, lower(?1))",
            )
            .bind(&project)
            .bind(&tasks)
            .execute(&pool)
            .await
            .unwrap();
            sqlx::query(
                "INSERT OR IGNORE INTO tasks_project_settings (project_id, tasks_kind, tasks_path) \
                 VALUES (?1, 'directory', ?2)",
            )
            .bind(&project)
            .bind(&tasks)
            .execute(&pool)
            .await
            .unwrap();
            pool.close().await;
        });
    })
    .join()
    .unwrap();
}

/// Lets a server restarted on a fixed TCP port avoid claiming that number for UDP, which another
/// socket may hold.
pub const WEBTRANSPORT_PORT_EPHEMERAL_ARGS: [&str; 2] = ["--webtransport-port", "0"];

/// Divides the waits between a test server's attempts at its configured hosts, through the
/// server's `--remote-host-timer-divisor`, so a test waits out a host's periodic listings and
/// retries in a fraction of their usual time.
#[derive(Clone, Copy, Debug)]
pub struct RemoteHostTimerDivisor(pub u32);

impl RemoteHostTimerDivisor {
    /// Keeps the server's own waits.
    pub const WHOLE: Self = Self(1);

    pub fn server_args(self) -> [String; 2] {
        ["--remote-host-timer-divisor".to_owned(), self.0.to_string()]
    }

    /// How long the server waits for what takes `wait` with whole timers.
    pub fn divide(self, wait: Duration) -> Duration {
        wait / self.0
    }
}

/// Owns a running server and reaps it on drop, including after a readiness panic.
/// Cleanup is best-effort and never panics.
pub struct ServerProcess {
    child: Option<Child>,
    port: u16,
    /// The installation the server runs from, which outlives it.
    #[cfg(unix)]
    installation: Option<tailscale_installation::TailscaleInstallation>,
}

impl ServerProcess {
    pub fn port(&self) -> u16 {
        self.port
    }

    /// Keeps `installation`, which the server runs from, until the server is dropped.
    #[cfg(unix)]
    pub fn running_from(
        mut self,
        installation: tailscale_installation::TailscaleInstallation,
    ) -> Self {
        self.installation = Some(installation);
        self
    }

    /// Returns the server PID for `/proc` child-process assertions.
    pub fn pid(&self) -> u32 {
        self.child.as_ref().unwrap().id()
    }

    /// Stops the server as its service manager does, with SIGTERM, and waits for it to finish
    /// shutting down; `restart` then starts another on the same port.
    #[cfg(unix)]
    pub fn stop(&mut self) {
        let Some(mut child) = self.child.take() else {
            return;
        };
        let signalled = Command::new("kill")
            .arg(child.id().to_string())
            .status()
            .unwrap();
        assert!(signalled.success(), "could not signal mimux-server");
        let deadline = Instant::now() + Duration::from_secs(10);
        while child.try_wait().unwrap().is_none() {
            let stopping = Instant::now() < deadline;
            if !stopping {
                let _ = child.kill();
                let _ = child.wait();
            }
            assert!(stopping, "mimux-server did not stop within 10s of SIGTERM");
            thread::sleep(Duration::from_millis(20));
        }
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
            #[cfg(unix)]
            installation: self.installation.take(),
        };
        assert_eq!(
            wait_for_bound_port(restarted.child.as_mut().unwrap()).unwrap(),
            self.port,
            "restarted server changed its listener port"
        );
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

/// The child must pipe stdout and report its bound address after starting with port zero.
pub fn spawn_on_free_port(spawn: impl FnOnce(u16) -> Child) -> ServerProcess {
    let mut server = ServerProcess {
        child: Some(spawn(0)),
        port: 0,
        #[cfg(unix)]
        installation: None,
    };
    server.port = wait_for_bound_port(server.child.as_mut().unwrap()).unwrap();
    wait_until_listening(server.port, server.child.as_mut().unwrap());
    server
}

fn wait_for_bound_port(child: &mut Child) -> anyhow::Result<u16> {
    use anyhow::Context as _;

    let stdout = child.stdout.take().context("server stdout must be piped")?;
    let (sender, receiver) = mpsc::sync_channel(1);
    thread::spawn(move || {
        let mut reader = BufReader::new(stdout);
        let mut line = String::new();
        let result = reader.by_ref().take(1024).read_line(&mut line);
        let _ = sender.send(result.map(|_| line));
        let _ = std::io::copy(&mut reader, &mut std::io::sink());
    });
    let line = receiver
        .recv_timeout(Duration::from_secs(5))
        .context("mimux-server did not report its listener within 5s")?
        .context("reading mimux-server startup output")?;
    let address: SocketAddr = line
        .strip_prefix("mimux-server up: http://")
        .and_then(|value| value.split_whitespace().next())
        .and_then(|value| value.parse().ok())
        .with_context(|| format!("mimux-server did not report a bound address: {line:?}"))?;
    anyhow::ensure!(
        address.ip().is_loopback(),
        "server listener is not loopback"
    );
    anyhow::ensure!(address.port() != 0, "server listener port is still zero");
    Ok(address.port())
}

fn wait_until_listening(port: u16, child: &mut Child) {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let status = child.try_wait().unwrap();
        assert!(
            status.is_none(),
            "mimux-server exited before listening on 127.0.0.1:{port}: {status:?}"
        );
        if TcpStream::connect(("127.0.0.1", port)).is_ok() {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "mimux-server did not listen on 127.0.0.1:{port} within 5s"
        );
        thread::sleep(Duration::from_millis(20));
    }
}

/// Waits up to five seconds for the structured log at `log` to hold an event `accepts`,
/// returning that event.
pub async fn logged_event(
    log: &Path,
    accepts: impl Fn(&serde_json::Value) -> bool,
) -> Option<serde_json::Value> {
    for _ in 0..100 {
        let found = std::fs::read_to_string(log)
            .unwrap_or_default()
            .lines()
            .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
            .find(|event| accepts(event));
        if found.is_some() {
            return found;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    None
}

pub fn test_credential() -> String {
    mimux_models::connections::ConnectionCredential::from_bytes([0x42; 32])
        .expose()
        .to_owned()
}

#[derive(Clone)]
pub struct TestAuthorization;

impl tonic::service::Interceptor for TestAuthorization {
    fn call(
        &mut self,
        mut request: tonic::Request<()>,
    ) -> Result<tonic::Request<()>, tonic::Status> {
        request.metadata_mut().insert(
            "authorization",
            format!("Bearer {}", test_credential()).parse().unwrap(),
        );
        Ok(request)
    }
}

pub type Channel =
    tonic::service::interceptor::InterceptedService<tonic::transport::Channel, TestAuthorization>;

pub async fn connect(port: u16) -> Channel {
    connect_at(loopback(port)).await
}

/// A channel to the server that listens at `address`, such as a box in the network lab.
pub async fn connect_at(address: SocketAddr) -> Channel {
    let channel = tonic::transport::Endpoint::from_shared(format!("http://{address}"))
        .unwrap()
        .connect()
        .await
        .unwrap();
    Channel::new(channel, TestAuthorization)
}

/// The directory [`isolated_command`] names in `MIMUX_RUNTIME_DIR`, which holds the local socket
/// of each server it starts in `root`.
pub fn runtime_directory(root: &Path) -> std::path::PathBuf {
    root.join("mimux-runtime")
}

/// A channel to the local socket of the server in `root` that listens on `port`, which needs no
/// credential.
pub async fn connect_local(root: &Path, port: u16) -> tonic::transport::Channel {
    let port = mimux_local_transport::ConfiguredServerPort::try_new(port).unwrap();
    mimux_local_transport::LocalEndpoint::from_runtime_directory(runtime_directory(root), port)
        .unwrap()
        .connect(
            std::time::Duration::from_secs(5),
            std::time::Duration::from_secs(30),
        )
        .await
        .unwrap()
}

pub async fn stream_bootstrap(port: u16) -> mimux_wire::pb::OpenStreamConnectionResponse {
    stream_bootstrap_at(loopback(port)).await
}

pub fn stream_origin(address: SocketAddr) -> String {
    if address.ip().is_loopback() {
        format!("http://{address}")
    } else {
        format!("https://{address}")
    }
}

/// Opens a stream connection as a page served at `address` does, whose WebTransport address
/// names the same host.
pub async fn stream_bootstrap_at(
    address: SocketAddr,
) -> mimux_wire::pb::OpenStreamConnectionResponse {
    let mut request = tonic::Request::new(mimux_wire::pb::OpenStreamConnectionRequest {});
    request
        .metadata_mut()
        .insert("origin", stream_origin(address).parse().unwrap());
    mimux_wire::pb::connection_service_client::ConnectionServiceClient::new(
        connect_at(address).await,
    )
    .open_stream_connection(request)
    .await
    .unwrap()
    .into_inner()
}

pub async fn stream_connection(port: u16) -> streaming::StreamConnection {
    let bootstrap = stream_bootstrap(port).await;
    streaming::StreamConnection::connect(bootstrap, &stream_origin(loopback(port)))
        .await
        .unwrap()
}

/// The length-prefixed frames `input` carries, as an observing box sends them to `mimux workspace
/// watch`, until it closes.
pub fn received_frames(
    mut input: impl tokio::io::AsyncRead + Unpin + Send + 'static,
) -> tokio::sync::mpsc::Receiver<Vec<u8>> {
    use tokio::io::AsyncReadExt as _;

    let (frames, received) = tokio::sync::mpsc::channel(4);
    tokio::spawn(async move {
        while let Ok(length) = input.read_u32().await {
            let mut frame = vec![0; usize::try_from(length).unwrap()];
            if input.read_exact(&mut frame).await.is_err() || frames.send(frame).await.is_err() {
                return;
            }
        }
    });
    received
}

pub async fn open_stream(
    port: u16,
    request: mimux_wire::pb::stream_open::Request,
) -> streaming::ClientStream {
    stream_connection(port).await.open(request).await.unwrap()
}

/// Describes a project that takes every default setting.
pub fn new_project(
    id: &str,
    display_name: &str,
    directory: impl AsRef<Path>,
    mux_session_name: &str,
) -> mimux_models::NewProject {
    mimux_models::NewProject::new(
        mimux_models::ProjectId::try_new(id.to_owned()).unwrap(),
        mimux_models::ProjectName::try_new(display_name.to_owned()).unwrap(),
        mimux_models::ProjectPath::try_new(directory.as_ref().to_path_buf()).unwrap(),
        mimux_models::ProjectMuxSessionName::try_new(mux_session_name.to_owned()).unwrap(),
    )
}

/// Requests the project's creation without profile membership.
pub fn create_project_request(
    project: &mimux_models::NewProject,
) -> mimux_wire::pb::CreateProjectRequest {
    mimux_wire::pb::CreateProjectRequest {
        project: Some(project.into()),
        profile_id: None,
    }
}

fn loopback(port: u16) -> SocketAddr {
    SocketAddr::from((std::net::Ipv4Addr::LOCALHOST, port))
}

#[cfg(target_os = "linux")]
pub mod fake_logind;
#[cfg(target_os = "linux")]
pub mod network_lab;
pub mod push;
pub mod streaming;
#[cfg(unix)]
pub mod tailscale_installation;
