//! Disposable server processes for browser performance workloads.

use std::{
    net::{TcpListener, TcpStream},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail};
use mimux_client::{MimuxClient, request};
use mimux_models::{NewProject, ProjectId, ProjectMuxSessionName, ProjectName, ProjectPath};
use mimux_wire::pb::{
    AddProfileProjectsRequest, CreateProfileRequest, CreateProjectRequest, ProfileFileFilter,
    SetActiveProfileRequest, SetProfileFileFilterRequest,
};

use crate::{
    dist_dir,
    fixtures::{self, MultiplexerFixture},
    repo_root,
};

/// How long the server may take to accept its first connection.
const LISTEN_TIMEOUT: Duration = Duration::from_secs(6);
/// How long the server may take to exit after `SIGTERM` before it is killed.
const SHUTDOWN_GRACE: Duration = Duration::from_secs(2);

/// The name the benchmark server's configuration gives its machine, which session names and
/// workspace URLs carry once the app learns it.
pub const MACHINE_NAME: &str = "benchmark-host";

/// Server configuration for a performance workload.
#[derive(Default)]
pub struct ServerOptions {
    pub stream_network: bool,
    /// Captures server output for process-boundary measurements when supplied.
    pub log_path: Option<PathBuf>,
    /// Working directory for the child, which seeds the terminal's start directory.
    pub cwd: Option<PathBuf>,
    /// Overrides `$HOME`, the Files tab's default listing root.
    pub home: Option<PathBuf>,
    /// Projects inserted through gRPC into this server's isolated store.
    pub projects: Vec<TrackedProjectSeed>,
    /// Passes `--mux <kind>` and puts the fixture's executable first on `PATH`.
    pub multiplexer: Option<MultiplexerFixture>,
    /// Seeds a profile over gRPC once the server is listening.
    pub profile: Option<ProfileSeed>,
    /// The `config.toml` the server reads through `MIMUX_CONFIG`, such as its `[[apps]]`.
    pub config: Option<String>,
    /// Variables the server gets after the harness's own, such as a multiplexer fixture's runtime
    /// directory in place of the harness's private one.
    pub environment: Vec<(String, std::ffi::OsString)>,
    /// Arguments the server gets after the harness's own, such as a shortened wait.
    pub arguments: Vec<String>,
    /// The machine name `[remote] name` gives the server, [`MACHINE_NAME`] without one.
    pub machine_name: Option<String>,
    /// A database the server starts from, copied into its data home, such as another server's
    /// snapshot, so both recognize one paired device.
    pub database: Option<PathBuf>,
    /// The loopback port the server listens at, for a check whose other processes must name the
    /// server's page before it starts; a free one without it.
    pub port: Option<u16>,
}

impl ServerOptions {
    /// Configures one coherent project catalog and multiplexer session set.
    ///
    /// # Errors
    ///
    /// Returns an error when the project layout is invalid or the multiplexer fixture fails.
    pub fn tracked_projects(projects: Vec<TrackedProjectSeed>) -> Result<Self> {
        let (home, multiplexer) = tracked_project_fixtures(&projects)?;
        Ok(Self {
            home: Some(home),
            projects,
            multiplexer: Some(multiplexer),
            ..Self::default()
        })
    }

    /// Configures tracked projects and seeds one profile with their project IDs.
    ///
    /// # Errors
    ///
    /// Returns an error when the project layout is invalid or the multiplexer fixture fails.
    pub fn tracked_profile(
        profile_name: impl Into<String>,
        projects: Vec<TrackedProjectSeed>,
        file_filter: ProfileFileFilterSeed,
    ) -> Result<Self> {
        let project_ids = projects
            .iter()
            .map(|project| project.project_id.clone())
            .collect();
        let mut options = Self::tracked_projects(projects)?;
        options.profile = Some(ProfileSeed {
            profile_name: profile_name.into(),
            project_ids,
            file_filter,
        });
        Ok(options)
    }
}

/// One tracked project whose catalog identity and terminal session must agree.
pub struct TrackedProjectSeed {
    path: PathBuf,
    project_id: String,
    display_name: String,
    mux_session_name: String,
    session_present_initially: bool,
}

impl TrackedProjectSeed {
    /// Creates one tracked project fixture entry.
    pub fn new(
        path: impl Into<PathBuf>,
        project_id: impl Into<String>,
        display_name: impl Into<String>,
        mux_session_name: impl Into<String>,
    ) -> Self {
        Self {
            path: path.into(),
            project_id: project_id.into(),
            display_name: display_name.into(),
            mux_session_name: mux_session_name.into(),
            session_present_initially: true,
        }
    }

    /// Starts the multiplexer fixture without this project's session.
    #[must_use]
    pub fn without_initial_session(mut self) -> Self {
        self.session_present_initially = false;
        self
    }

    fn create_request(&self) -> Result<CreateProjectRequest> {
        let project = NewProject::new(
            ProjectId::try_new(self.project_id.clone()).context("validating tracked project ID")?,
            ProjectName::try_new(self.display_name.clone())
                .context("validating tracked project name")?,
            ProjectPath::try_new(self.directory_as_str()?.into())
                .context("validating tracked project directory")?,
            ProjectMuxSessionName::try_new(self.mux_session_name.clone())
                .context("validating tracked project session name")?,
        );
        Ok(CreateProjectRequest {
            project: Some((&project).into()),
            profile_id: None,
        })
    }

    fn directory_as_str(&self) -> Result<&str> {
        self.path
            .to_str()
            .with_context(|| format!("tracked project path is not UTF-8: {}", self.path.display()))
    }
}

fn tracked_project_fixtures(
    projects: &[TrackedProjectSeed],
) -> Result<(PathBuf, MultiplexerFixture)> {
    let home = projects
        .first()
        .and_then(|project| project.path.parent())
        .context("tracked project fixtures need a project path with a parent")?
        .to_path_buf();
    let session_names = projects
        .iter()
        .filter(|project| project.session_present_initially)
        .map(|project| project.mux_session_name.as_str())
        .collect::<Vec<_>>();
    for project in projects {
        let relative = project.path.strip_prefix(&home).with_context(|| {
            format!(
                "tracked project {} is outside fixture home {}",
                project.path.display(),
                home.display(),
            )
        })?;
        if relative.as_os_str().is_empty() {
            bail!(
                "tracked project {} must be below fixture home {}",
                project.path.display(),
                home.display(),
            );
        }
        project.directory_as_str()?;
    }
    let multiplexer = fixtures::tmux(&session_names)?;
    Ok((home, multiplexer))
}

/// A profile seeded before browser navigation.
pub struct ProfileSeed {
    /// The profile name.
    pub profile_name: String,
    /// The project IDs the profile should contain.
    pub project_ids: Vec<String>,
    /// The saved filter that selects the profile's initial Files listing.
    pub file_filter: ProfileFileFilterSeed,
}

/// A profile's saved initial-listing filter.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum ProfileFileFilterSeed {
    /// Start Files with the profile's project folders.
    #[default]
    ProfileProjects,
}

impl ProfileFileFilterSeed {
    const fn as_wire(self) -> ProfileFileFilter {
        match self {
            Self::ProfileProjects => ProfileFileFilter::ProfileProjects,
        }
    }
}

/// A running `mimux-server`, reaped on drop.
pub struct ServerProcess {
    stream_network: Option<crate::stream_network::StreamNetwork>,
    child: Option<Child>,
    port: u16,
    browser_cookie: tokio::sync::OnceCell<playwright_rs::protocol::Cookie>,
    /// Held so the temporary data home outlives the server.
    data_home: tempfile::TempDir,
    /// Held so the native autostart boundary stays isolated and executable.
    _autostart: fixtures::AutostartFixture,
    /// Held so the executable fixture outlives the server's lazy operations.
    _multiplexer: Option<MultiplexerFixture>,
}

impl ServerProcess {
    pub fn configure_stream_link(&self, link: crate::stream_network::StreamLink) -> Result<()> {
        self.stream_network
            .as_ref()
            .context("stream network fixture is not enabled")?
            .configure(link);
        Ok(())
    }

    pub fn reset_stream_traffic(&self) -> Result<()> {
        self.stream_network
            .as_ref()
            .context("stream network fixture is not enabled")?
            .reset_traffic();
        Ok(())
    }

    pub fn stream_traffic(&self) -> Result<crate::stream_network::StreamTraffic> {
        Ok(self
            .stream_network
            .as_ref()
            .context("stream network fixture is not enabled")?
            .traffic())
    }

    pub fn pause_streams(&self, duration: Duration) -> Result<()> {
        self.stream_network
            .as_ref()
            .context("stream network fixture is not enabled")?
            .pause(duration);
        Ok(())
    }

    /// Silences the browser's current stream connection for good while new ones pass, as an
    /// iPhone leaves a connection whose state it dropped while suspended.
    pub fn abandon_stream_connection(&self) -> Result<()> {
        self.stream_network
            .as_ref()
            .context("stream network fixture is not enabled")?
            .abandon_current_connection();
        Ok(())
    }

    pub async fn client(&self) -> Result<MimuxClient> {
        let credential =
            mimux_infra::connections::read_host_credential(&self.data_home.path().join("mimux"))?;
        Ok(MimuxClient::connect_authenticated(
            self.origin(),
            format!("Bearer {}", credential.expose()).parse()?,
        )
        .await?)
    }

    pub async fn authorize(&self, page: &playwright_rs::protocol::Page) -> Result<()> {
        let cookie = self
            .browser_cookie
            .get_or_try_init(|| Box::pin(self.pair_browser()))
            .await?;
        page.context()?
            .add_cookies(std::slice::from_ref(cookie))
            .await?;
        Ok(())
    }

    /// Pairs `page`'s browser on its own, unlike `authorize`, whose browsers share one pairing,
    /// which the first app to store a device credential revokes.
    ///
    /// # Errors
    ///
    /// Returns an error when the server refuses the pairing or the cookie cannot be set.
    pub async fn authorize_anew(&self, page: &playwright_rs::protocol::Page) -> Result<()> {
        let cookie = self.pair_browser().await?;
        page.context()?
            .add_cookies(std::slice::from_ref(&cookie))
            .await?;
        Ok(())
    }

    /// Pairs a browser and returns the cookie that names its pairing.
    async fn pair_browser(&self) -> Result<playwright_rs::protocol::Cookie> {
        let grant = self
            .client()
            .await?
            .connections()
            .issue_pairing_credential(request(mimux_wire::pb::IssuePairingCredentialRequest {
                origin: self.origin(),
                passcode: None,
            }))
            .await?
            .into_inner();
        let mut exchange = request(mimux_wire::pb::PairDeviceRequest {
            credential: grant.credential,
            label: "Benchmark browser".to_owned(),
            credential_in_response: false,
        });
        exchange
            .metadata_mut()
            .insert("origin", self.origin().parse()?);
        let paired = MimuxClient::connect(self.origin())
            .await?
            .connections()
            .pair_device(exchange)
            .await?;
        let cookie = paired
            .metadata()
            .get("set-cookie")
            .context("pairing returned no cookie")?
            .to_str()?
            .split(';')
            .next()
            .context("empty pairing cookie")?;
        let (name, value) = cookie.split_once('=').context("invalid pairing cookie")?;
        Ok(playwright_rs::protocol::Cookie::new(name, value)
            .domain("127.0.0.1")
            .http_only(true)
            .same_site("Strict"))
    }

    /// The server's isolated data home.
    #[must_use]
    pub fn data_home(&self) -> &Path {
        self.data_home.path()
    }

    #[must_use]
    pub fn pid(&self) -> Option<u32> {
        self.child.as_ref().map(Child::id)
    }

    /// The server's loopback origin, for example `http://127.0.0.1:7701`.
    #[must_use]
    pub fn origin(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }

    /// Builds a URL on this server from a path or query string.
    #[must_use]
    pub fn url(&self, suffix: &str) -> String {
        format!("{}{suffix}", self.origin())
    }
}

fn stop_server(child: &mut Child) {
    terminate(child);
    if !wait_for_exit(child, SHUTDOWN_GRACE) {
        let _ = child.kill();
    }
    let _ = child.wait();
}

impl Drop for ServerProcess {
    fn drop(&mut self) {
        if let Some(mut child) = self.child.take() {
            stop_server(&mut child);
        }
    }
}

/// Resolves the `mimux-server` binary, preferring `$MIMUX_SERVER_EXE`.
#[must_use]
pub fn server_exe() -> Option<PathBuf> {
    if let Some(explicit) = std::env::var_os("MIMUX_SERVER_EXE") {
        let path = PathBuf::from(explicit);
        return path.is_file().then_some(path);
    }
    let release = repo_root().join("target/release/mimux-server");
    release.exists().then_some(release)
}

/// Explains why the built application is unavailable, or `None` when both
/// halves are present.
#[must_use]
pub fn built_app_missing_reason() -> Option<String> {
    if server_exe().is_none() {
        return Some("mimux-server executable is missing; run `just build --release` or correct MIMUX_SERVER_EXE".into());
    }
    // A client build leaves only its encodings; `trunk serve` leaves the shell uncompressed.
    let dist = dist_dir();
    if !dist.join("index.html").exists() && !dist.join("index.html.zst").exists() {
        return Some(
            "crates/mimux-server/browser-dist not built (run `just build --release`)".into(),
        );
    }
    None
}

/// A runtime directory inside `data_home`, so the server's local socket and anything else it
/// keeps there stay away from the live session's `XDG_RUNTIME_DIR`; fixtures that run their own
/// multiplexer pass theirs through `ServerOptions::environment`, which applies after it.
fn private_runtime_directory(data_home: &Path) -> Result<PathBuf> {
    let runtime = data_home.join("runtime");
    std::fs::create_dir_all(&runtime).context("creating the server's runtime directory")?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(&runtime, std::fs::Permissions::from_mode(0o700))
            .context("keeping the server's runtime directory private")?;
    }
    Ok(runtime)
}

/// Bus addresses where nothing listens, so the server reaches no logind, idle monitor, or other
/// bus of this machine's, unless a check gives its own through `ServerOptions::environment`.
fn no_buses(data_home: &Path) -> [(&'static str, String); 2] {
    [
        (
            "DBUS_SYSTEM_BUS_ADDRESS",
            format!("unix:path={}", data_home.join("no-system-bus").display()),
        ),
        (
            "DBUS_SESSION_BUS_ADDRESS",
            format!("unix:path={}", data_home.join("no-session-bus").display()),
        ),
    ]
}

/// Chooses an available loopback TCP port.
///
/// # Errors
///
/// Returns an error when the loopback socket cannot be bound or queried.
pub fn free_tcp_port() -> Result<u16> {
    TcpListener::bind("127.0.0.1:0")
        .context("binding an ephemeral loopback port")?
        .local_addr()
        .context("reading the ephemeral loopback address")
        .map(|address| address.port())
}

/// Starts `mimux-server` on an ephemeral port and waits until it accepts
/// connections.
///
/// The server takes ownership of any fixtures in `options`. They live in
/// temporary directories the server resolves lazily, so the process must
/// outlive them rather than the caller.
///
/// # Errors
///
/// Returns an error when the binary is missing, the process exits before
/// listening, or the project and profile seeds fail.
pub async fn start(options: ServerOptions) -> Result<ServerProcess> {
    let exe = server_exe().context("mimux-server release exe not built")?;
    let data_home = tempfile::tempdir().context("creating a temporary XDG_DATA_HOME")?;
    let autostart = fixtures::autostart()?;
    let database_path = mimux_infra::db::database_path_in(data_home.path());
    if let Some(database) = &options.database {
        std::fs::create_dir_all(
            database_path
                .parent()
                .context("the database has a directory")?,
        )?;
        std::fs::copy(database, &database_path).context("copying the server's database")?;
    }
    let migration_pool = mimux_infra::db::build_migration_pool(&database_path).await?;
    mimux_infra::db::migrate_database(&database_path, &migration_pool).await?;
    migration_pool.close().await;
    let port = match options.port {
        Some(port) => port,
        None => free_tcp_port()?,
    };

    let stream_network = if options.stream_network {
        Some(crate::stream_network::StreamNetwork::start(port).await?)
    } else {
        None
    };
    let mut command = Command::new(exe);
    if stream_network.is_some() {
        command.args(["--webtransport-interface", "127.0.0.2"]);
    } else {
        command.args(["--webtransport-port", "0"]);
    }
    command
        .args(["--interface", "127.0.0.1", "--port", &port.to_string()])
        .env("XDG_DATA_HOME", data_home.path())
        .env("XDG_STATE_HOME", data_home.path())
        .env(
            "XDG_RUNTIME_DIR",
            private_runtime_directory(data_home.path())?,
        )
        .env("XDG_CONFIG_HOME", autostart.config_home())
        .envs(no_buses(data_home.path()))
        .stdout(Stdio::null())
        .stderr(Stdio::null());

    // The server refuses to start without this machine's name; `options.config` holds tables.
    let config = format!(
        "[remote]\nname = \"{}\"\n\n{}",
        options.machine_name.as_deref().unwrap_or(MACHINE_NAME),
        options.config.as_deref().unwrap_or_default()
    );
    let config_path = data_home.path().join("config.toml");
    std::fs::write(&config_path, config).context("writing the server's config.toml")?;
    command.env("MIMUX_CONFIG", config_path);

    if let Some(path) = &options.log_path {
        let log = std::fs::File::create(path).context("creating the server log")?;
        command.stdout(log.try_clone()?).stderr(log);
    }

    let mut executable_directories = vec![autostart.executable_directory()];

    if let Some(cwd) = &options.cwd {
        command.current_dir(cwd);
    }
    if let Some(home) = &options.home {
        command.env("HOME", home).env("USERPROFILE", home);
    }
    if let Some(multiplexer) = &options.multiplexer {
        command.args(["--mux", multiplexer.kind]);
        executable_directories.insert(0, multiplexer.directory.path());
    }
    command.env(
        "PATH",
        fixtures::path_with_fixtures_first(&executable_directories)?,
    );
    command.envs(
        options
            .environment
            .iter()
            .map(|(name, value)| (name, value)),
    );
    command.args(&options.arguments);

    let child = command.spawn().context("spawning mimux-server")?;
    let mut server = ServerProcess {
        stream_network,
        child: Some(child),
        port,
        browser_cookie: tokio::sync::OnceCell::new(),
        data_home,
        _autostart: autostart,
        _multiplexer: options.multiplexer,
    };
    wait_until_listening(&mut server).await?;

    seed_server(&server, &options.projects, options.profile.as_ref()).await?;
    Ok(server)
}

async fn wait_until_listening(server: &mut ServerProcess) -> Result<()> {
    let port = server.port;
    let credential_path = server
        .data_home
        .path()
        .join("mimux")
        .join(mimux_models::connections::HostCredentialFile::NAME);
    let child = server
        .child
        .as_mut()
        .context("mimux-server child missing during startup")?;
    let deadline = Instant::now() + LISTEN_TIMEOUT;
    loop {
        // The socket is bound before connection credentials are written.
        if credential_path.is_file() && TcpStream::connect(("127.0.0.1", port)).is_ok() {
            return Ok(());
        }
        if let Some(status) = child.try_wait().context("polling mimux-server status")? {
            bail!("mimux-server exited before listening on 127.0.0.1:{port}: {status}");
        }
        if Instant::now() >= deadline {
            bail!("mimux-server did not listen on 127.0.0.1:{port} within {LISTEN_TIMEOUT:?}");
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

async fn seed_server(
    server: &ServerProcess,
    projects: &[TrackedProjectSeed],
    profile: Option<&ProfileSeed>,
) -> Result<()> {
    if projects.is_empty() && profile.is_none() {
        return Ok(());
    }

    let client = server
        .client()
        .await
        .context("connecting the fixture seed gRPC client")?;
    for project in projects {
        client
            .projects()
            .create_project(request(project.create_request()?))
            .await
            .with_context(|| format!("creating seeded project {}", project.project_id))?;
    }
    if let Some(profile) = profile {
        seed_profile(&client, profile).await?;
    }
    Ok(())
}

async fn seed_profile(client: &MimuxClient, seed: &ProfileSeed) -> Result<()> {
    let profile_id = client
        .profiles()
        .create_profile(request(CreateProfileRequest {
            profile_name: seed.profile_name.clone(),
        }))
        .await
        .context("creating the seeded profile")?
        .into_inner()
        .profile_id;
    client
        .profiles()
        .set_active_profile(request(SetActiveProfileRequest { profile_id }))
        .await
        .context("activating the seeded profile")?;
    client
        .profiles()
        .add_profile_projects(request(AddProfileProjectsRequest {
            profile_id,
            project_ids: seed.project_ids.clone(),
        }))
        .await
        .context("adding projects to the seeded profile")?;
    client
        .profiles()
        .set_profile_file_filter(request(SetProfileFileFilterRequest {
            profile_id,
            file_filter: seed.file_filter.as_wire().into(),
        }))
        .await
        .context("setting the seeded profile file filter")?;
    Ok(())
}

/// Sends `SIGTERM` so the server runs its shutdown path; `Child::kill` would
/// send `SIGKILL` and skip it.
fn terminate(child: &mut Child) {
    #[cfg(unix)]
    {
        // Safety: `kill(2)` with a pid this process owns and a valid signal.
        unsafe {
            libc::kill(i32::try_from(child.id()).unwrap_or(i32::MAX), libc::SIGTERM);
        }
    }
    #[cfg(not(unix))]
    {
        let _ = child.kill();
    }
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
        thread::sleep(Duration::from_millis(20));
    }
}
