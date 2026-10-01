#![cfg(target_os = "linux")]

use std::{
    error::Error,
    ffi::OsString,
    fs,
    os::unix::fs::PermissionsExt as _,
    path::{Path, PathBuf},
    process::{Command, Output},
};

use sqlx::{Connection as _, sqlite::SqliteConnectOptions};

type TestResult<T = ()> = Result<T, Box<dyn Error>>;

static TEST_MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!("../mimux-migrator/migrations");

struct Fixture {
    directory: tempfile::TempDir,
    bin_directory: PathBuf,
    config: PathBuf,
    data_home: PathBuf,
    systemctl_log: PathBuf,
    service_state: PathBuf,
    xdg_config_home: PathBuf,
}

impl Fixture {
    fn new() -> TestResult<Self> {
        let directory = tempfile::tempdir()?;
        let bin_directory = directory.path().join("bin");
        let home = directory.path().join("home");
        let fixture = Self {
            config: directory.path().join("config/mimux.toml"),
            data_home: directory.path().join("data"),
            systemctl_log: directory.path().join("systemctl.log"),
            service_state: directory.path().join("service.state"),
            xdg_config_home: directory.path().join("xdg-config"),
            bin_directory,
            directory,
        };
        fs::create_dir_all(&fixture.bin_directory)?;
        fs::create_dir_all(home)?;
        fixture.write_executable(
            "tmux",
            "#!/bin/sh\n[ \"$*\" = \"-V\" ] && { printf 'tmux 3.5a\\n'; exit 0; }\nexit 64\n",
        )?;
        fixture.write_executable("systemctl", SYSTEMCTL_FIXTURE)?;
        Ok(fixture)
    }

    fn run(&self, executable: &Path, arguments: &[&str]) -> TestResult<Output> {
        Ok(self.command(executable)?.args(arguments).output()?)
    }

    fn command(&self, executable: &Path) -> TestResult<Command> {
        let mut command = Command::new(executable);
        command
            .env("PATH", self.path()?)
            .env("HOME", self.directory.path().join("home"))
            .env("MIMUX_CONFIG", &self.config)
            .env("MIMUX_TEST_SERVICE_STATE", &self.service_state)
            .env("MIMUX_TEST_SYSTEMCTL_LOG", &self.systemctl_log)
            .env("XDG_CONFIG_HOME", &self.xdg_config_home)
            .env("XDG_DATA_HOME", &self.data_home)
            .env("XDG_STATE_HOME", self.directory.path().join("state"))
            .env_remove("MIMUX_PORT");
        Ok(command)
    }

    fn isolated_runtime(&self, server: Option<&str>) -> TestResult<PathBuf> {
        let directory = self.directory.path().join("runtime");
        fs::create_dir_all(&directory)?;
        let mimux = directory.join("mimux");
        fs::copy(env!("CARGO_BIN_EXE_mimux"), &mimux)?;
        if let Some(server) = server {
            write_executable(&directory.join("mimux-server"), server)?;
        }
        Ok(mimux)
    }

    fn unit_path(&self) -> PathBuf {
        self.xdg_config_home.join("systemd/user/mimux.service")
    }

    fn database_path(&self) -> PathBuf {
        self.data_home.join("mimux/mimux.db")
    }

    fn system_settings(&self) -> TestResult<(String, bool)> {
        let database_path = self.database_path();
        Ok(tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?
            .block_on(async move {
                let mut connection = sqlx::SqliteConnection::connect_with(
                    &SqliteConnectOptions::new()
                        .filename(database_path)
                        .create_if_missing(false),
                )
                .await?;
                sqlx::query_as(
                    "SELECT terminal_shell_lifecycle, autostart_enabled FROM system_settings",
                )
                .fetch_one(&mut connection)
                .await
            })?)
    }

    fn migrate_database(&self) -> TestResult {
        let database_path = self.database_path();
        let database_directory = database_path.parent().ok_or_else(|| {
            std::io::Error::other(format!(
                "database path has no parent: {}",
                database_path.display()
            ))
        })?;
        fs::create_dir_all(database_directory)?;
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?
            .block_on(async move {
                let pool = sqlx::SqlitePool::connect_with(
                    SqliteConnectOptions::new()
                        .filename(database_path)
                        .create_if_missing(true),
                )
                .await?;
                TEST_MIGRATOR.run(&pool).await
            })?;
        Ok(())
    }

    fn set_terminal_shell_lifecycle(&self, lifecycle: &str) -> TestResult {
        let database_path = self.database_path();
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?
            .block_on(async move {
                let mut connection = sqlx::SqliteConnection::connect_with(
                    &SqliteConnectOptions::new()
                        .filename(database_path)
                        .create_if_missing(false),
                )
                .await?;
                sqlx::query(
                    "UPDATE system_settings SET terminal_shell_lifecycle = ?1 \
                     WHERE system_settings_id = 1",
                )
                .bind(lifecycle)
                .execute(&mut connection)
                .await?;
                Ok::<_, sqlx::Error>(())
            })?;
        Ok(())
    }

    fn project_command(&self, port: u16, arguments: &[&str]) -> TestResult<Output> {
        Ok(self
            .command(Path::new(env!("CARGO_BIN_EXE_mimux")))?
            .env("MIMUX_DATABASE_PATH", self.database_path())
            .env("NO_COLOR", "1")
            .args(["--port", &port.to_string(), "project"])
            .args(arguments)
            .output()?)
    }

    fn write_executable(&self, name: &str, body: &str) -> std::io::Result<()> {
        write_executable(&self.bin_directory.join(name), body)
    }

    fn path(&self) -> Result<OsString, std::env::JoinPathsError> {
        std::env::join_paths(std::iter::once(self.bin_directory.clone()).chain(
            std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()),
        ))
    }
}

#[test]
fn project_commands_drive_the_authenticated_catalog_and_state_changes() -> TestResult {
    let fixture = Fixture::new()?;
    let directory = fixture.directory.path().join("project");
    fs::create_dir_all(&directory)?;
    let server = fixture.start_server()?;

    let payload = serde_json::json!({
        "id": " mux ",
        "display_name": " Mimux ",
        "directory": directory,
        "mux_session_name": "mimux",
    })
    .to_string();
    let added = fixture.project_command(server.port, &["add", &payload])?;
    assert!(added.status.success(), "{}", stderr(&added));
    assert_eq!(String::from_utf8(added.stdout)?, "Added project: MUX\n");
    assert!(added.stderr.is_empty());
    assert!(!fixture.systemctl_log.exists());

    let duplicate = fixture.project_command(server.port, &["add", &payload, "--json"])?;
    assert_eq!(duplicate.status.code(), Some(4), "{}", stderr(&duplicate));
    assert!(duplicate.stdout.is_empty());
    assert!(!duplicate.stderr.is_empty());

    let missing = fixture.project_command(server.port, &["get", "ZZZ"])?;
    assert_eq!(missing.status.code(), Some(6), "{}", stderr(&missing));
    assert!(missing.stdout.is_empty());

    let listed = fixture.project_command(server.port, &["list"])?;
    assert!(listed.status.success(), "{}", stderr(&listed));
    assert_eq!(String::from_utf8(listed.stdout)?, "MUX :: Mimux (active)\n");

    let got = fixture.project_command(server.port, &["get", "MUX"])?;
    assert!(got.status.success(), "{}", stderr(&got));
    let project: serde_json::Value = serde_json::from_slice(&got.stdout)?;
    assert_eq!(project["id"], "MUX");
    assert_eq!(project["status"], "active");
    assert_eq!(project["directory"], directory.to_string_lossy().as_ref());
    assert_eq!(project["display_name"], "Mimux");
    assert_eq!(project["mux_session_name"], "mimux");
    assert_eq!(project["color"], serde_json::Value::Null);
    assert_eq!(project["viewable_extensions"], serde_json::json!(["md"]));
    assert_eq!(project["file_ignore_mode"], "gitignore");
    assert_eq!(
        project["upload_directory"],
        serde_json::json!({"kind": "relative", "path": ".mimux/uploaded"})
    );
    assert_eq!(project["push_notifications"], "follows_device");
    assert_eq!(
        project["terminal_layout"]["terminal_layout_id"],
        serde_json::Value::Null
    );

    let paused = fixture.project_command(server.port, &["pause", "MUX", "--json"])?;
    assert!(paused.status.success(), "{}", stderr(&paused));
    let state: serde_json::Value = serde_json::from_slice(&paused.stdout)?;
    assert_eq!(state, serde_json::json!({"id": "MUX", "status": "paused"}));
    let listed = fixture.project_command(server.port, &["list", "--json"])?;
    assert!(listed.status.success(), "{}", stderr(&listed));
    let projects: serde_json::Value = serde_json::from_slice(&listed.stdout)?;
    assert_eq!(projects[0]["status"], "paused");

    let repeated = fixture.project_command(server.port, &["pause", "MUX"])?;
    assert_eq!(repeated.status.code(), Some(4), "{}", stderr(&repeated));
    assert!(repeated.stdout.is_empty());
    assert!(!repeated.stderr.is_empty());

    let resumed = fixture.project_command(server.port, &["resume", "MUX"])?;
    assert!(resumed.status.success(), "{}", stderr(&resumed));
    assert_eq!(String::from_utf8(resumed.stdout)?, "Resumed project: MUX\n");
    Ok(())
}

#[test]
fn project_add_sends_optional_settings_and_reports_rpc_failures() -> TestResult {
    let fixture = Fixture::new()?;
    let directory = fixture.directory.path().join("project");
    fs::create_dir_all(&directory)?;
    let server = fixture.start_server()?;
    let uploads = fixture.directory.path().join("uploads");
    let payload = serde_json::json!({
        "id": "TEST",
        "display_name": "Custom project",
        "directory": directory,
        "mux_session_name": "custom",
        "color": "#A0DD72",
        "viewable_extensions": ["RS", ".md", "rs"],
        "file_ignore_mode": "show_all",
        "upload_directory": {"kind": "absolute", "path": uploads},
        "push_notifications": "disabled",
        "terminal_layout": {"terminal_layout_id": 1},
    });
    let mut missing_profile = payload.clone();
    missing_profile["profile_id"] = serde_json::json!(999);
    let rejected = fixture.project_command(server.port, &["add", &missing_profile.to_string()])?;
    assert_eq!(rejected.status.code(), Some(6), "{}", stderr(&rejected));
    assert!(rejected.stdout.is_empty());
    assert!(!rejected.stderr.is_empty());

    let added = fixture.project_command(server.port, &["add", &payload.to_string(), "--json"])?;
    assert!(added.status.success(), "{}", stderr(&added));
    assert!(added.stderr.is_empty());
    let state: serde_json::Value = serde_json::from_slice(&added.stdout)?;
    assert_eq!(state, serde_json::json!({"id": "TEST", "status": "active"}));

    let got = fixture.project_command(server.port, &["get", "TEST"])?;
    assert!(got.status.success(), "{}", stderr(&got));
    let project: serde_json::Value = serde_json::from_slice(&got.stdout)?;
    assert_eq!(project["display_name"], "Custom project");
    assert_eq!(project["mux_session_name"], "custom");
    assert_eq!(project["color"], "#a0dd72");
    assert_eq!(
        project["viewable_extensions"],
        serde_json::json!(["rs", "md"])
    );
    assert_eq!(project["file_ignore_mode"], "show_all");
    assert_eq!(
        project["upload_directory"],
        serde_json::json!({"kind": "absolute", "path": uploads})
    );
    assert_eq!(project["push_notifications"], "disabled");
    assert_eq!(project["terminal_layout"]["terminal_layout_id"], 1);
    assert!(!fixture.systemctl_log.exists());
    Ok(())
}

#[test]
fn setup_is_repeatable_and_registers_a_stopped_service_without_tailscale() -> TestResult {
    let fixture = Fixture::new()?;
    fixture.write_executable("tmux", "#!/bin/sh\nexit 64\n")?;
    let mimux = Path::new(env!("CARGO_BIN_EXE_mimux"));

    for _ in 0..2 {
        let output = fixture.run(mimux, &["setup"])?;
        assert!(output.status.success(), "{}", stderr(&output));
    }

    assert_eq!(
        fs::read_to_string(&fixture.config)?,
        "[server]\nport = 7681\n"
    );
    assert!(!fixture.data_home.join("mimux/mimux.db").exists());
    let unit = fs::read_to_string(fixture.unit_path())?;
    assert!(unit.contains(env!("CARGO_BIN_EXE_mimux-server")), "{unit}");
    assert!(unit.contains("--port 7681"), "{unit}");
    assert!(!unit.contains("WantedBy="), "{unit}");
    assert!(!unit.contains("tailscale"), "{unit}");
    assert!(!fixture.service_state.exists());
    Ok(())
}

#[test]
fn lifecycle_and_autostart_are_explicit_independent_commands() -> TestResult {
    let fixture = Fixture::new()?;
    let mimux = Path::new(env!("CARGO_BIN_EXE_mimux"));
    assert!(fixture.run(mimux, &["setup"])?.status.success());
    fixture.migrate_database()?;

    assert!(fixture.run(mimux, &["up"])?.status.success());
    assert_eq!(fs::read_to_string(&fixture.service_state)?, "running\n");
    assert!(fixture.run(mimux, &["down"])?.status.success());
    assert_eq!(fs::read_to_string(&fixture.service_state)?, "stopped\n");

    assert!(
        fixture
            .run(mimux, &["autostart", "enable"])?
            .status
            .success()
    );
    assert!(fs::read_to_string(fixture.unit_path())?.contains("WantedBy="));
    assert_eq!(fixture.system_settings()?, ("shell".to_owned(), true));
    assert!(fixture.run(mimux, &["setup"])?.status.success());
    assert!(fs::read_to_string(fixture.unit_path())?.contains("WantedBy="));
    assert_eq!(fixture.system_settings()?, ("shell".to_owned(), true));
    assert!(
        fixture
            .run(mimux, &["autostart", "disable"])?
            .status
            .success()
    );
    assert!(!fs::read_to_string(fixture.unit_path())?.contains("WantedBy="));
    assert_eq!(fixture.system_settings()?, ("shell".to_owned(), false));

    assert!(
        !fixture.systemctl_log.exists()
            || !fs::read_to_string(&fixture.systemctl_log)?.contains("tailscale")
    );
    Ok(())
}

#[test]
fn setup_requires_a_multiplexer_only_when_the_existing_database_selects_it() -> TestResult {
    for (lifecycle, version_command) in [("tmux", "tmux -V"), ("zellij", "zellij --version")] {
        let fixture = Fixture::new()?;
        let mimux = Path::new(env!("CARGO_BIN_EXE_mimux"));
        assert!(fixture.run(mimux, &["setup"])?.status.success());
        fixture.migrate_database()?;
        fixture.set_terminal_shell_lifecycle(lifecycle)?;
        fixture.write_executable(lifecycle, "#!/bin/sh\nexit 64\n")?;

        let output = fixture.run(mimux, &["setup"])?;

        assert_eq!(output.status.code(), Some(5), "{}", stderr(&output));
        assert!(stderr(&output).contains(version_command));
        assert_eq!(fixture.system_settings()?, (lifecycle.to_owned(), false));
    }
    Ok(())
}

#[test]
fn down_remains_available_when_configuration_is_invalid() -> TestResult {
    let fixture = Fixture::new()?;
    fs::create_dir_all(fixture.config.parent().unwrap())?;
    fs::write(&fixture.config, "[server]\nport = 0\n")?;

    let output = fixture.run(Path::new(env!("CARGO_BIN_EXE_mimux")), &["down"])?;

    assert!(output.status.success(), "{}", stderr(&output));
    Ok(())
}

#[test]
fn setup_rejects_mismatched_or_partial_runtime_before_mutation() -> TestResult {
    let fixture = Fixture::new()?;
    let mismatched =
        fixture.isolated_runtime(Some("#!/bin/sh\nprintf 'mimux-server 9.9.9\\n'\n"))?;

    let output = fixture.run(&mismatched, &["setup"])?;
    assert_eq!(output.status.code(), Some(5), "{}", stderr(&output));
    assert!(stderr(&output).contains("does not match"));
    assert!(!fixture.config.exists());
    assert!(!fixture.unit_path().exists());
    assert!(!fixture.systemctl_log.exists());

    let partial_fixture = Fixture::new()?;
    let partial = partial_fixture.isolated_runtime(None)?;
    let output = partial_fixture.run(&partial, &["setup"])?;
    assert_eq!(output.status.code(), Some(5), "{}", stderr(&output));
    assert!(stderr(&output).contains("mimux-server"));
    assert!(!partial_fixture.systemctl_log.exists());
    Ok(())
}

#[test]
fn database_preflight_failure_leaves_an_existing_service_running_and_unchanged() -> TestResult {
    let fixture = Fixture::new()?;
    let server = matching_binary("mimux-server", true);
    let mimux = fixture.isolated_runtime(Some(&server))?;
    let unit = fixture.unit_path();
    fs::create_dir_all(unit.parent().unwrap())?;
    fs::write(&unit, "old unit\n")?;
    fs::write(&fixture.service_state, "running\n")?;
    fs::create_dir_all(fixture.database_path().parent().unwrap())?;
    fs::write(fixture.database_path(), "not a sqlite database")?;

    let output = fixture.run(&mimux, &["setup"])?;

    assert_eq!(output.status.code(), Some(1), "{}", stderr(&output));
    assert!(stderr(&output).contains("opening the Mimux database"));
    assert_eq!(fs::read_to_string(&fixture.service_state)?, "running\n");
    assert_eq!(fs::read_to_string(unit)?, "old unit\n");
    assert!(!fixture.config.exists());
    assert!(!fixture.systemctl_log.exists());
    Ok(())
}

fn matching_binary(name: &str, succeeds: bool) -> String {
    let final_command = if succeeds { "exit 0" } else { "exit 23" };
    format!(
        "#!/bin/sh\nif [ \"${{1-}}\" = \"--version\" ]; then printf '{name} {}\\n'; exit 0; fi\n{final_command}\n",
        env!("CARGO_PKG_VERSION")
    )
}

fn write_executable(path: &Path, body: &str) -> std::io::Result<()> {
    fs::write(path, body)?;
    fs::set_permissions(path, fs::Permissions::from_mode(0o755))
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

const SYSTEMCTL_FIXTURE: &str = r#"#!/bin/sh
set -eu
printf '%s\n' "$*" >> "$MIMUX_TEST_SYSTEMCTL_LOG"
unit="$XDG_CONFIG_HOME/systemd/user/mimux.service"
case "$*" in
  '--user status mimux')
    [ -f "$unit" ] || exit 4
    [ -f "$MIMUX_TEST_SERVICE_STATE" ] && [ "$(cat "$MIMUX_TEST_SERVICE_STATE")" = running ] && exit 0
    exit 3
    ;;
  '--user start mimux') printf 'running\n' > "$MIMUX_TEST_SERVICE_STATE" ;;
  '--user stop mimux') printf 'stopped\n' > "$MIMUX_TEST_SERVICE_STATE" ;;
  '--user disable '*) ;;
  '--user enable '*) ;;
  '--user daemon-reload') ;;
  *) printf 'unexpected systemctl arguments: %s\n' "$*" >&2; exit 64 ;;
esac
"#;

struct RunningServer {
    child: std::process::Child,
    port: u16,
}

impl Drop for RunningServer {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Fixture {
    fn start_server(&self) -> TestResult<RunningServer> {
        use std::io::{BufRead as _, Read as _};
        let child = self
            .command(Path::new(env!("CARGO_BIN_EXE_mimux-server")))?
            .args(["--port", "0"])
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .spawn()?;
        let mut server = RunningServer { child, port: 0 };
        let stdout = server
            .child
            .stdout
            .take()
            .ok_or("server stdout is absent")?;
        let (sender, receiver) = std::sync::mpsc::sync_channel(1);
        std::thread::spawn(move || {
            let mut reader = std::io::BufReader::new(stdout);
            let mut line = String::new();
            let result = reader
                .by_ref()
                .take(1024)
                .read_line(&mut line)
                .map(|_| line);
            let _ = sender.send(result);
            let _ = std::io::copy(&mut reader, &mut std::io::sink());
        });
        let line = receiver.recv_timeout(std::time::Duration::from_secs(8))??;
        let address: std::net::SocketAddr = line
            .strip_prefix("mimux-server up: http://")
            .and_then(|line| line.split_whitespace().next())
            .ok_or("server startup address is absent")?
            .parse()?;
        server.port = address.port();
        Ok(server)
    }
}

#[test]
fn connection_commands_control_the_running_server_without_restarting_it() -> TestResult {
    let fixture = Fixture::new()?;
    let mut server = fixture.start_server()?;
    let pid = server.child.id();
    let executable = Path::new(env!("CARGO_BIN_EXE_mimux"));
    let port = server.port.to_string();
    for _ in 0..2 {
        let opened = fixture.run(executable, &["--port", &port, "connect", "--no-open"])?;
        assert!(
            opened.status.success(),
            "{}",
            String::from_utf8_lossy(&opened.stderr)
        );
        assert!(String::from_utf8_lossy(&opened.stdout).contains("/settings/connections#setup="));
        assert!(server.child.try_wait()?.is_none());
        assert_eq!(server.child.id(), pid);
    }
    assert!(!fixture.systemctl_log.exists());
    let enabled = fixture.run(executable, &["--port", &port, "lan", "enable"])?;
    assert!(
        enabled.status.success(),
        "{}",
        String::from_utf8_lossy(&enabled.stderr)
    );
    let status = fixture.run(executable, &["--port", &port, "lan", "status", "--json"])?;
    assert!(
        status.status.success(),
        "{}",
        String::from_utf8_lossy(&status.stderr)
    );
    let status: serde_json::Value = serde_json::from_slice(&status.stdout)?;
    assert_eq!(status["schema_version"], 1);
    assert_eq!(status["enabled"], true);
    let paired = fixture.run(executable, &["--port", &port, "pair", "--json"])?;
    assert!(paired.status.success(), "{}", stderr(&paired));
    let grant: serde_json::Value = serde_json::from_slice(&paired.stdout)?;
    assert_eq!(grant["schema_version"], 1);
    assert!(grant["url"].as_str().unwrap().contains("/#pair="));
    assert!(grant["expires_at_unix_seconds"].as_i64().unwrap() > 0);
    let invalid = fixture.run(
        executable,
        &["--port", &port, "pair", "--origin", "http://example.com"],
    )?;
    assert_eq!(invalid.status.code(), Some(5));
    assert!(stderr(&invalid).contains("not a reported LAN address"));
    let devices = fixture.run(executable, &["--port", &port, "devices", "list", "--json"])?;
    assert!(
        devices.status.success(),
        "{}",
        String::from_utf8_lossy(&devices.stderr)
    );
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&devices.stdout)?["devices"],
        serde_json::json!([])
    );
    let disabled = fixture.run(executable, &["--port", &port, "lan", "disable"])?;
    assert!(disabled.status.success());
    assert!(server.child.try_wait()?.is_none());
    assert_eq!(server.child.id(), pid);
    Ok(())
}
