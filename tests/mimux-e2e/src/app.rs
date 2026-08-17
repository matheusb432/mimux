//! The `mimux-server` process under test.
//!
//! Each spec gets its own server on an ephemeral port with its own
//! `XDG_DATA_HOME`, so specs running concurrently cannot see each other's
//! state. [`ServerProcess`] reaps the child on drop, which covers a panicking
//! spec as well as a passing one.

use std::{
    net::{TcpListener, TcpStream},
    path::PathBuf,
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail};

use crate::{
    dist_dir,
    fixtures::{self, LoomFixture, MultiplexerFixture, ProjectRow},
    repo_root,
};

/// How long the server may take to accept its first connection.
const LISTEN_TIMEOUT: Duration = Duration::from_secs(6);
/// How long the server may take to exit after `SIGTERM` before it is killed.
const SHUTDOWN_GRACE: Duration = Duration::from_secs(2);

/// How a spec wants its `mimux-server` configured.
#[derive(Default)]
pub struct ServerOptions {
    /// Working directory for the child, which seeds the terminal's start directory.
    pub cwd: Option<PathBuf>,
    /// Overrides `$HOME`, the Files tab's default listing root.
    pub home: Option<PathBuf>,
    /// Project catalog fixture. [`start`] installs an empty catalog when absent.
    pub loom: Option<LoomFixture>,
    /// Passes `--mux <kind>` and puts the fixture's executable first on `PATH`.
    pub multiplexer: Option<MultiplexerFixture>,
    /// Seeds a profile over HTTP once the server is listening.
    pub profile: Option<ProfileSeed>,
}

impl ServerOptions {
    /// Configures one coherent Loom project catalog and multiplexer session set.
    ///
    /// # Errors
    ///
    /// Returns an error when either executable fixture cannot be created.
    pub fn tracked_projects(projects: Vec<TrackedProjectSeed>) -> Result<Self> {
        let (home, loom, multiplexer, _) = tracked_project_fixtures(projects)?;
        Ok(Self {
            home: Some(home),
            loom: Some(loom),
            multiplexer: Some(multiplexer),
            ..Self::default()
        })
    }

    /// Configures tracked projects and seeds one profile with their project IDs.
    ///
    /// # Errors
    ///
    /// Returns an error when either executable fixture cannot be created.
    pub fn tracked_profile(
        profile_name: impl Into<String>,
        projects: Vec<TrackedProjectSeed>,
        file_filter: ProfileFileFilterSeed,
    ) -> Result<Self> {
        let (home, loom, multiplexer, project_ids) = tracked_project_fixtures(projects)?;
        Ok(Self {
            home: Some(home),
            loom: Some(loom),
            multiplexer: Some(multiplexer),
            profile: Some(ProfileSeed {
                profile_name: profile_name.into(),
                project_ids,
                file_filter,
            }),
            ..Self::default()
        })
    }
}

/// One tracked project whose catalog identity and terminal session must agree.
pub struct TrackedProjectSeed {
    path: PathBuf,
    project_id: String,
    title: String,
    mux_session_name: String,
}

impl TrackedProjectSeed {
    /// Creates one tracked project fixture entry.
    pub fn new(
        path: impl Into<PathBuf>,
        project_id: impl Into<String>,
        title: impl Into<String>,
        mux_session_name: impl Into<String>,
    ) -> Self {
        Self {
            path: path.into(),
            project_id: project_id.into(),
            title: title.into(),
            mux_session_name: mux_session_name.into(),
        }
    }
}

fn tracked_project_fixtures(
    projects: Vec<TrackedProjectSeed>,
) -> Result<(PathBuf, LoomFixture, MultiplexerFixture, Vec<String>)> {
    let home = projects
        .first()
        .and_then(|project| project.path.parent())
        .context("tracked project fixtures need a project path with a parent")?
        .to_path_buf();
    let session_names = projects
        .iter()
        .map(|project| project.mux_session_name.as_str())
        .collect::<Vec<_>>();
    let multiplexer = fixtures::tmux(&session_names)?;
    let project_ids = projects
        .iter()
        .map(|project| project.project_id.clone())
        .collect();
    let rows = projects
        .into_iter()
        .map(|project| -> Result<ProjectRow> {
            let relative = project.path.strip_prefix(&home).with_context(|| {
                format!(
                    "tracked project {} is outside fixture home {}",
                    project.path.display(),
                    home.display(),
                )
            })?;
            let relative = relative
                .to_str()
                .filter(|relative| !relative.is_empty())
                .context("tracked project fixture path is not a non-empty UTF-8 path")?;
            Ok(ProjectRow {
                source: format!("~/{relative}"),
                id: project.project_id,
                title: project.title,
                mux_session_name: project.mux_session_name,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    let loom = fixtures::loom(&rows)?;
    Ok((home, loom, multiplexer, project_ids))
}

/// A profile created and activated before the spec navigates.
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
    /// Start Files in the user's home folder.
    AllFiles,
}

impl ProfileFileFilterSeed {
    fn as_str(self) -> &'static str {
        match self {
            Self::ProfileProjects => "profile_projects",
            Self::AllFiles => "all_files",
        }
    }
}

/// A running `mimux-server`, reaped on drop.
pub struct ServerProcess {
    child: Option<Child>,
    port: u16,
    /// Held so the temporary data home outlives the server.
    _data_home: tempfile::TempDir,
    /// Held so the scripted executables outlive the server that resolves them;
    /// the server looks them up lazily, long after startup returns.
    _fixtures: (Option<MultiplexerFixture>, Option<LoomFixture>),
}

impl ServerProcess {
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

impl Drop for ServerProcess {
    fn drop(&mut self) {
        if let Some(mut child) = self.child.take() {
            terminate(&mut child);
            if !wait_for_exit(&mut child, SHUTDOWN_GRACE) {
                let _ = child.kill();
            }
            let _ = child.wait();
        }
    }
}

/// Resolves the `mimux-server` binary, preferring `$MIMUX_SERVER_EXE`.
#[must_use]
pub fn server_exe() -> Option<PathBuf> {
    if let Some(explicit) = std::env::var_os("MIMUX_SERVER_EXE") {
        let path = PathBuf::from(explicit);
        if path.exists() {
            return Some(path);
        }
    }
    let release = repo_root().join("target/release/mimux-server");
    release.exists().then_some(release)
}

/// Explains why the built application is unavailable, or `None` when both
/// halves are present.
#[must_use]
pub fn built_app_missing_reason() -> Option<String> {
    if server_exe().is_none() {
        return Some("mimux-server release exe not built (run `just build --release`)".into());
    }
    if !dist_dir().join("index.html").exists() {
        return Some(
            "crates/frontend/mimux-client/dist not built (run `just build --release`)".into(),
        );
    }
    None
}

/// Reserves a free loopback port by binding and immediately releasing it.
///
/// # Errors
///
/// Returns an error when the loopback socket cannot be bound or queried.
fn free_port() -> Result<u16> {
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
/// listening, or the profile seed fails.
pub async fn start(mut options: ServerOptions) -> Result<ServerProcess> {
    let exe = server_exe().context("mimux-server release exe not built")?;
    let data_home = tempfile::tempdir().context("creating a temporary XDG_DATA_HOME")?;
    let port = free_port()?;
    if options.loom.is_none() {
        options.loom = Some(fixtures::loom(&[]).context("creating an empty Loom fixture")?);
    }

    let mut command = Command::new(exe);
    command
        .args(["--interface", "127.0.0.1", "--port", &port.to_string()])
        .env("XDG_DATA_HOME", data_home.path())
        .stdout(Stdio::null())
        .stderr(Stdio::null());

    if let Some(cwd) = &options.cwd {
        command.current_dir(cwd);
    }
    if let Some(home) = &options.home {
        command.env("HOME", home);
    }
    if let Some(loom) = &options.loom {
        command.args(["--loom", &loom.executable.to_string_lossy()]);
    }
    if let Some(multiplexer) = &options.multiplexer {
        command.args(["--mux", multiplexer.kind]);
        command.env("PATH", multiplexer.path_with_fixture_first()?);
    }

    let child = command.spawn().context("spawning mimux-server")?;
    let mut server = ServerProcess {
        child: Some(child),
        port,
        _data_home: data_home,
        _fixtures: (options.multiplexer, options.loom),
    };
    wait_until_listening(&mut server).await?;

    if let Some(seed) = options.profile.as_ref() {
        seed_profile(&server, seed).await?;
    }
    Ok(server)
}

async fn wait_until_listening(server: &mut ServerProcess) -> Result<()> {
    let port = server.port;
    let child = server
        .child
        .as_mut()
        .context("mimux-server child missing during startup")?;
    let deadline = Instant::now() + LISTEN_TIMEOUT;
    loop {
        if TcpStream::connect(("127.0.0.1", port)).is_ok() {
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

async fn seed_profile(server: &ServerProcess, seed: &ProfileSeed) -> Result<()> {
    let client = reqwest::Client::new();
    post_json(
        &client,
        &server.url("/profiles"),
        &serde_json::json!({ "profile_name": seed.profile_name }),
    )
    .await?;
    post_json(
        &client,
        &server.url("/profiles/active"),
        &serde_json::json!({ "profile_name": seed.profile_name }),
    )
    .await?;
    let profile_name_encoded = seed.profile_name.replace('/', "%2F");
    post_json(
        &client,
        &server.url(&format!("/profiles/{profile_name_encoded}/projects")),
        &serde_json::json!({ "project_ids": seed.project_ids }),
    )
    .await?;
    patch_json(
        &client,
        &server.url(&format!("/profiles/{profile_name_encoded}/file-filter")),
        &serde_json::json!({ "file_filter": seed.file_filter.as_str() }),
    )
    .await?;
    Ok(())
}

async fn post_json(client: &reqwest::Client, url: &str, body: &serde_json::Value) -> Result<()> {
    let response = client
        .post(url)
        .json(body)
        .send()
        .await
        .with_context(|| format!("POST {url}"))?;
    let status = response.status();
    if status.is_success() {
        return Ok(());
    }
    let detail = response.text().await.unwrap_or_default();
    bail!("POST {url} failed with {status}: {detail}")
}

async fn patch_json(client: &reqwest::Client, url: &str, body: &serde_json::Value) -> Result<()> {
    let response = client
        .patch(url)
        .json(body)
        .send()
        .await
        .with_context(|| format!("PATCH {url}"))?;
    let status = response.status();
    if status.is_success() {
        return Ok(());
    }
    let detail = response.text().await.unwrap_or_default();
    bail!("PATCH {url} failed with {status}: {detail}")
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
