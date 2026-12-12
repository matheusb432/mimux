mod process;
mod project;
pub use process::CommandTestExt;
#[cfg(unix)]
mod session;
#[path = "../../../pwf-cli/src/test_style.rs"]
pub mod style;
#[cfg(target_os = "linux")]
pub mod terminal;

use std::{
    fs,
    path::{Path, PathBuf},
    process::{Child, Command, Output, Stdio},
    time::{Duration, Instant},
};

use anyhow::{Context as _, bail};
use assert_cmd::prelude::OutputAssertExt as _;
pub use project::{
    ProjectFixture, add_payload, assert_failure, assert_project, run_server_with_database,
    success_json, write_project_rename_fixture,
};
use pwf_models::{project::ProjectId, task::TaskId};
use serde_json::{Value, json};
#[cfg(unix)]
pub use session::SessionFixture;
use tempfile::TempDir;

/// The port whose instance every process fixture serves and selects, in its own runtime directory.
pub const SERVER_PORT: mimux_local_transport::ConfiguredServerPort =
    mimux_local_transport::ConfiguredServerPort::DEFAULT;

fn binary_path(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join("target")
        .join("release")
        .join(format!("{name}{}", std::env::consts::EXE_SUFFIX))
}

pub fn command() -> Command {
    let mut command = Command::new(binary_path("pwf"));
    command
        .env("MIMUX_PORT", SERVER_PORT.to_string())
        .env("NO_COLOR", "1")
        .env_remove("CLICOLOR_FORCE")
        .env_remove("FORCE_COLOR");
    command
}

pub struct DatabaseFixture {
    server: ServerProcess,
    path: PathBuf,
    home: PathBuf,
}

impl DatabaseFixture {
    pub fn new(path: PathBuf) -> anyhow::Result<Self> {
        let home = path
            .parent()
            .context("database fixture path has no parent")?
            .join("home");
        fs::create_dir_all(&home)?;
        let server = ServerProcess::start(&path, &home, &[])?;
        Ok(Self { server, path, home })
    }

    pub fn command(&self) -> Command {
        self.command_with_home(&self.home)
    }

    /// The home directory [`Self::command`] gives its processes.
    pub fn home(&self) -> &Path {
        &self.home
    }

    pub fn command_with_home(&self, home: &Path) -> Command {
        let mut command = command();
        configure_command(&mut command, &self.path, home, &self.server.data_root);
        command
    }

    pub fn command_args(&self, arguments: &[&str]) -> Command {
        let mut command = self.command();
        command.args(arguments);
        command
    }

    #[cfg(unix)]
    pub fn write_user_config(&self, source: &str) -> anyhow::Result<PathBuf> {
        let path = config_directory(&self.home).join("pwf").join("config.toml");
        fs::create_dir_all(path.parent().context("user config path has no parent")?)?;
        fs::write(&path, source)?;
        Ok(path)
    }

    #[cfg(unix)]
    pub fn write_client_config(&self, source: &str) -> anyhow::Result<PathBuf> {
        let path = config_directory(&self.home).join("pwf").join("client.toml");
        fs::create_dir_all(path.parent().context("client config path has no parent")?)?;
        fs::write(&path, source)?;
        Ok(path)
    }

    /// Kills the fixture server, as when another box's forward or server goes away.
    /// Makes `projects` the active mimux profile's in the test server's catalogue, or, with
    /// `None`, leaves no profile active.
    pub fn set_default_scope(&self, scope: Option<(&str, &[&str])>) -> anyhow::Result<()> {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        runtime.block_on(async {
            let pool = pwf_infra::database::build_pool(&self.path).await?;
            pwf_infra::project_catalogue_fake::FakeProjectCatalogue::scope_default_set(
                &pool, scope,
            )
            .await?;
            pool.close().await;
            Ok(())
        })
    }

    pub fn stop_server(&mut self) {
        let _ = self.server.child.kill();
        let _ = self.server.child.wait();
    }

    #[cfg(unix)]
    pub fn restart_server_with_env(&mut self, environment: &[(&str, &str)]) -> anyhow::Result<()> {
        self.stop_server();
        self.server = ServerProcess::start(&self.path, &self.home, environment)?;
        Ok(())
    }

    /// Names the fixture server's socket, as an SSH forward on another box would target it.
    pub fn server_socket_path(&self) -> anyhow::Result<PathBuf> {
        Ok(self.server.endpoint()?.path().to_path_buf())
    }

    pub async fn claim_task(&self, id: &str) -> anyhow::Result<pwf_client::task::TaskClaimStream> {
        let endpoint = self.server.endpoint()?;
        let client = pwf_client::PwfClient::connect(&endpoint)
            .await?
            .with_box_name("desktop".parse()?);
        let mut claim = client
            .task()
            .claim_task(pwf_client::pb::ClaimTaskRequest {
                task_id: id.into(),
                agent: "claude".into(),
                ..Default::default()
            })
            .await?;
        let event = tokio::time::timeout(Duration::from_secs(5), claim.next()).await??;
        anyhow::ensure!(
            matches!(
                event.and_then(|response| response.event),
                Some(pwf_client::pb::claim_task_response::Event::Granted(_))
            ),
            "task claim was not granted"
        );
        Ok(claim)
    }

    pub async fn session_setup(
        &self,
        id: &str,
    ) -> anyhow::Result<Option<pwf_client::pb::SessionSetup>> {
        let endpoint = self.server.endpoint()?;
        let response = pwf_client::PwfClient::connect(&endpoint)
            .await?
            .task()
            .get_session_setup(pwf_client::pb::GetSessionSetupRequest {
                task_id: id.into(),
                wait_seconds: 15,
            })
            .await?;
        Ok(response.setup)
    }

    /// Records a setup as a frontend would, for driving the hidden supervisor directly.
    pub async fn start_session_setup(&self, id: &str, log_path: &Path) -> anyhow::Result<String> {
        let endpoint = self.server.endpoint()?;
        let response = pwf_client::PwfClient::connect(&endpoint)
            .await?
            .task()
            .report_session_setup_started(pwf_client::pb::ReportSessionSetupStartedRequest {
                task_ids: vec![id.into()],
                log_path: log_path.to_string_lossy().into_owned(),
            })
            .await?;
        match response.outcome {
            Some(pwf_client::pb::report_session_setup_started_response::Outcome::Started(
                started,
            )) => Ok(started.setup_id),
            outcome => anyhow::bail!("expected the setup to start: {outcome:?}"),
        }
    }

    #[cfg(unix)]
    pub fn write_title_config(&self, source: &str) -> anyhow::Result<PathBuf> {
        let path = config_directory(&self.home).join("pwf").join("titles.toml");
        fs::create_dir_all(path.parent().context("title config path has no parent")?)?;
        fs::write(&path, source)?;
        Ok(path)
    }

    pub fn add_directory_project(
        &self,
        project_id: &ProjectId,
        title: &str,
        project_path: &Path,
        tasks_path: &Path,
    ) {
        let payload = json!({
            "id": project_id.as_ref(),
            "title": title,
            "source": {"value": project_path},
            "tasks": {"kind": "directory", "path": tasks_path},
        })
        .to_string();
        self.command()
            .args(["project", "add", "--kind", "directory", &payload])
            .assert()
            .success();
    }
}

struct ServerProcess {
    child: Child,
    data_root: PathBuf,
    log_path: PathBuf,
}

impl ServerProcess {
    fn endpoint(&self) -> std::io::Result<mimux_local_transport::LocalEndpoint> {
        mimux_local_transport::LocalEndpoint::from_runtime_directory(&self.data_root, SERVER_PORT)
    }

    fn start(
        database_path: &Path,
        home: &Path,
        environment: &[(&str, &str)],
    ) -> anyhow::Result<Self> {
        let root = database_path
            .parent()
            .context("database fixture path has no parent")?;
        let data_root = root.join("pwf-server-data");
        let state_root = root.join("xdg-state");
        let local_data_root = root.join("xdg-data");
        let log_path = root.join("pwf-server.stderr.log");
        fs::create_dir_all(&state_root)?;
        fs::create_dir_all(&local_data_root)?;
        let stderr = fs::File::create(&log_path)?;
        let mut command = Command::new(binary_path("pwf-test-server"));
        configure_command(&mut command, database_path, home, &data_root);
        let child = command
            .envs(environment.iter().copied())
            .env("XDG_STATE_HOME", &state_root)
            .env("XDG_DATA_HOME", &local_data_root)
            .env("RUST_LOG", "warn")
            .stdout(Stdio::null())
            .stderr(Stdio::from(stderr))
            .spawn()?;
        let mut server = Self {
            child,
            data_root,
            log_path,
        };
        wait_until_ready(&mut server, database_path, home)?;
        Ok(server)
    }
}

fn wait_until_ready(
    server: &mut ServerProcess,
    database_path: &Path,
    home: &Path,
) -> anyhow::Result<()> {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if let Some(status) = server.child.try_wait()? {
            bail!(
                "pwf-server exited with {status}: {}",
                fs::read_to_string(&server.log_path).unwrap_or_default()
            );
        }
        let mut probe = command();
        configure_command(&mut probe, database_path, home, &server.data_root);
        if probe
            .args(["project", "ls"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|status| status.success())
        {
            return Ok(());
        }
        if Instant::now() >= deadline {
            bail!(
                "pwf-server did not become ready: {}",
                fs::read_to_string(&server.log_path).unwrap_or_default()
            );
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

impl Drop for ServerProcess {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn configure_command(command: &mut Command, database_path: &Path, home: &Path, data_root: &Path) {
    command
        .env("PWF_TEST_DATABASE_PATH", database_path)
        .env("MIMUX_RUNTIME_DIR", data_root)
        .env("MIMUX_PORT", SERVER_PORT.to_string())
        .env("HOME", home)
        .env("USERPROFILE", home);
    #[cfg(unix)]
    command
        .env("XDG_CONFIG_HOME", config_directory(home))
        .env("XDG_DATA_HOME", home.join(".local/share"))
        .env("XDG_STATE_HOME", home.join(".local/state"))
        .env("XDG_CACHE_HOME", home.join(".cache"))
        .env("XDG_RUNTIME_DIR", home.join(".xdg-runtime"))
        .env_remove("DBUS_SESSION_BUS_ADDRESS");
}

#[cfg(unix)]
fn config_directory(home: &Path) -> PathBuf {
    #[cfg(target_os = "macos")]
    let relative = "Library/Application Support";
    #[cfg(not(target_os = "macos"))]
    let relative = ".config";
    home.join(relative)
}

pub struct ManagedProject {
    pub database: DatabaseFixture,
    _directory: TempDir,
}

impl ManagedProject {
    pub fn new(project_id: &ProjectId, title: &str) -> anyhow::Result<Self> {
        let directory = TempDir::new()?;
        let vault_path = directory.path().join("notes");
        let tasks_path = vault_path.join(title);
        let project_path = directory.path().join("project");
        fs::create_dir_all(&tasks_path)?;
        fs::create_dir_all(vault_path.join(".obsidian"))?;
        fs::create_dir_all(&project_path)?;
        fs::write(
            tasks_path.join(format!("{title}.md")),
            format!(
                "---\nid: {}\ntitle: {title}\n---\n",
                project_id.as_ref().to_ascii_lowercase()
            ),
        )?;
        let database = DatabaseFixture::new(directory.path().join("projects.sqlite3"))?;
        database.add_directory_project(project_id, title, &project_path, &tasks_path);
        Ok(Self {
            database,
            _directory: directory,
        })
    }
}

pub fn project_id(raw: &str) -> anyhow::Result<ProjectId> {
    Ok(ProjectId::try_new(raw)?)
}

pub fn task_id(raw: &str) -> anyhow::Result<TaskId> {
    Ok(TaskId::try_new(raw)?)
}

pub fn task_json(database: &DatabaseFixture, task_id: &TaskId) -> anyhow::Result<Value> {
    let output = database
        .command()
        .args(["task", "get", task_id.as_ref(), "--long=json"])
        .output()?;
    assert_success(&output, &format!("get {task_id}"));
    Ok(serde_json::from_slice(&output.stdout)?)
}

#[cfg(target_os = "linux")]
pub fn systemctl_stub(root: &Path) -> std::ffi::OsString {
    use std::os::unix::fs::PermissionsExt as _;
    let tools = root.join("tools");
    fs::create_dir(&tools).unwrap();
    let script = tools.join("systemctl");
    fs::write(
        &script,
        r#"#!/bin/bash
set -eu
printf '%s\n' "$*" >> "$PWF_SERVICE_TEST_ROOT/calls"
case "$2" in
  show)
    if [ -f "$PWF_SERVICE_TEST_ROOT/state" ]; then
      printf 'LoadState=loaded\nActiveState=%s\nMainPID=0\n' "$(cat "$PWF_SERVICE_TEST_ROOT/state")"
    else
      printf 'LoadState=not-found\nActiveState=inactive\nMainPID=0\n'
    fi
    if [ -f "$PWF_SERVICE_TEST_ROOT/properties" ]; then cat "$PWF_SERVICE_TEST_ROOT/properties"; fi
    ;;
  show-environment) ;;
  stop|enable) printf inactive > "$PWF_SERVICE_TEST_ROOT/state" ;;
  start) printf active > "$PWF_SERVICE_TEST_ROOT/state" ;;
  disable) rm "$PWF_SERVICE_TEST_ROOT/state" ;;
  daemon-reload) ;;
  *) exit 42 ;;
esac
"#,
    )
    .unwrap();
    fs::set_permissions(script, fs::Permissions::from_mode(0o755)).unwrap();
    let journal = tools.join("journalctl");
    fs::write(&journal, "#!/bin/sh\necho 'fixture startup failure'\n").unwrap();
    fs::set_permissions(journal, fs::Permissions::from_mode(0o755)).unwrap();
    std::env::join_paths(
        std::iter::once(tools).chain(std::env::split_paths(&std::env::var_os("PATH").unwrap())),
    )
    .unwrap()
}

pub fn assert_success(output: &Output, operation: &str) {
    assert!(
        output.status.success(),
        "{operation} failed\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}
