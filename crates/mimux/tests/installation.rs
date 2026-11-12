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
        self.api_command(port, &[&["project"], arguments].concat())
    }

    fn api(&self, port: u16, arguments: &[&str]) -> TestResult<Command> {
        let mut command = self.command(Path::new(env!("CARGO_BIN_EXE_mimux")))?;
        command
            .env("MIMUX_DATABASE_PATH", self.database_path())
            .env("NO_COLOR", "1")
            .args(["--port", &port.to_string()])
            .args(arguments);
        Ok(command)
    }

    fn api_command(&self, port: u16, arguments: &[&str]) -> TestResult<Output> {
        Ok(self.api(port, arguments)?.output()?)
    }

    fn api_command_with_input(
        &self,
        port: u16,
        arguments: &[&str],
        input: &[u8],
    ) -> TestResult<Output> {
        use std::io::Write as _;

        let mut child = self
            .api(port, arguments)?
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()?;
        let mut stdin = child.stdin.take().ok_or("mimux has no input pipe")?;
        stdin.write_all(input)?;
        drop(stdin);
        Ok(child.wait_with_output()?)
    }

    fn api_json(&self, port: u16, arguments: &[&str]) -> TestResult<serde_json::Value> {
        let output = self.api_command(port, arguments)?;
        assert!(
            output.status.success(),
            "{arguments:?}: {}",
            stderr(&output)
        );
        assert_eq!(output.stderr, b"", "{arguments:?}");
        Ok(serde_json::from_slice(&output.stdout)?)
    }

    fn api_success(&self, port: u16, arguments: &[&str]) -> TestResult {
        let output = self.api_command(port, arguments)?;
        assert!(
            output.status.success(),
            "{arguments:?}: {}",
            stderr(&output)
        );
        assert_eq!(output.stderr, b"", "{arguments:?}");
        Ok(())
    }

    fn api_failure(&self, port: u16, arguments: &[&str], code: i32) -> TestResult<Output> {
        let output = self.api_command(port, arguments)?;
        assert_eq!(
            output.status.code(),
            Some(code),
            "{arguments:?}: {}",
            stderr(&output)
        );
        assert_eq!(output.stdout, b"", "{arguments:?}");
        assert_ne!(output.stderr, b"", "{arguments:?}");
        Ok(output)
    }

    fn count_rows(&self, query: &'static str) -> TestResult<i64> {
        Ok(tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?
            .block_on(async {
                let mut connection = sqlx::SqliteConnection::connect_with(
                    &SqliteConnectOptions::new()
                        .filename(self.database_path())
                        .create_if_missing(false),
                )
                .await?;
                sqlx::query_scalar(query).fetch_one(&mut connection).await
            })?)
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
fn terminal_attach_help_needs_no_configuration_or_service() -> TestResult {
    let fixture = Fixture::new()?;
    let mimux = Path::new(env!("CARGO_BIN_EXE_mimux"));
    let output = fixture.run(mimux, &["terminal", "attach", "--help"])?;
    assert!(output.status.success(), "{}", stderr(&output));
    assert!(!fixture.config.exists());
    assert!(!fixture.systemctl_log.exists());
    Ok(())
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
    assert_eq!(added.stderr, b"");
    assert!(!fixture.systemctl_log.exists());

    let duplicate = fixture.project_command(server.port, &["add", &payload, "--json"])?;
    assert_eq!(duplicate.status.code(), Some(4), "{}", stderr(&duplicate));
    assert_eq!(duplicate.stdout, b"");
    assert_ne!(duplicate.stderr, b"");

    let missing = fixture.project_command(server.port, &["get", "ZZZ"])?;
    assert_eq!(missing.status.code(), Some(6), "{}", stderr(&missing));
    assert_eq!(missing.stdout, b"");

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
    assert_eq!(repeated.stdout, b"");
    assert_ne!(repeated.stderr, b"");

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
        "quick_read_mode": "exclude",
        "file_ignore_mode": "show_all",
        "upload_directory": {"kind": "absolute", "path": uploads},
        "push_notifications": "disabled",
        "terminal_layout": {"terminal_layout_id": 1},
    });
    let mut missing_profile = payload.clone();
    missing_profile["profile_id"] = serde_json::json!(999);
    let rejected = fixture.project_command(server.port, &["add", &missing_profile.to_string()])?;
    assert_eq!(rejected.status.code(), Some(6), "{}", stderr(&rejected));
    assert_eq!(rejected.stdout, b"");
    assert_ne!(rejected.stderr, b"");

    let added = fixture.project_command(server.port, &["add", &payload.to_string(), "--json"])?;
    assert!(added.status.success(), "{}", stderr(&added));
    assert_eq!(added.stderr, b"");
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
    assert_eq!(project["quick_read_mode"], "exclude");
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

fn result_id(record: &serde_json::Value) -> TestResult<String> {
    Ok(record["id"]
        .as_i64()
        .ok_or("mutation response omitted its ID")?
        .to_string())
}

#[test]
fn repeated_profile_tab_snapshots_release_stream_connections() -> TestResult {
    let fixture = Fixture::new()?;
    let server = fixture.start_server()?;
    let profile =
        result_id(&fixture.api_json(server.port, &["profile", "ensure-active", "--json"])?)?;
    for _ in 0..80 {
        let tabs = fixture.api_json(server.port, &["profile", "tabs", "list", &profile])?;
        assert_eq!(tabs["id"].as_i64(), profile.parse::<i64>().ok());
        assert_eq!(tabs["tabs"], serde_json::json!([]));
    }
    Ok(())
}

#[test]
fn profile_api_commands_persist_membership_settings_and_tabs() -> TestResult {
    use serde_json::json;

    let fixture = Fixture::new()?;
    let server = fixture.start_server()?;
    let port = server.port;
    let initial = fixture.api_json(port, &["profile", "ensure-active", "--json"])?;
    let work =
        result_id(&fixture.api_json(port, &["profile", "add", r#"{"name":"Work"}"#, "--json"])?)?;
    for (id, session) in [("MUX", "mimux"), ("APP", "application")] {
        let directory = fixture.directory.path().join(id);
        fs::create_dir_all(&directory)?;
        let payload = json!({"id": id, "display_name": id, "directory": directory, "mux_session_name": session, "quick_read_mode": "include", "viewable_extensions": ["MD"]}).to_string();
        fixture.api_success(port, &["project", "add", &payload])?;
    }
    fixture.api_success(port, &["profile", "projects", "add", &work, "MUX", "APP"])?;
    fixture.api_success(
        port,
        &[
            "profile",
            "projects",
            "move",
            &work,
            r#"{"project_id":"APP","position":1,"direction":"up","adjacent_project_id":"MUX"}"#,
        ],
    )?;
    let profile = fixture.api_json(port, &["profile", "get", &work])?;
    assert_eq!(profile["projects"], json!(["APP", "MUX"]));
    let edit = r#"{"projects":["MUX"],"projects_observed":["APP","MUX"]}"#;
    fixture.api_success(port, &["profile", "edit", &work, edit])?;
    fixture.api_success(port, &["profile", "edit", &work, edit])?;
    fixture.api_failure(
        port,
        &[
            "profile",
            "edit",
            &work,
            r#"{"projects":["APP"],"projects_observed":["APP","MUX"]}"#,
        ],
        4,
    )?;
    fixture.api_success(port, &["profile", "projects", "remove", &work, "MUX"])?;
    fixture.api_success(port, &["profile", "projects", "add", &work, "MUX", "APP"])?;
    fixture.api_success(port, &["profile", "file-filter", &work, "all_files"])?;
    fixture.api_success(port, &["profile", "activate", &work])?;
    assert_eq!(
        result_id(&fixture.api_json(port, &["profile", "active"])?)?,
        work
    );
    assert_eq!(
        result_id(&fixture.api_json(port, &["profile", "ensure-active", "--json"])?)?,
        work
    );
    let appearance = json!({"appearance": {"icon": "heart", "color": "#628ee8"}, "appearance_observed": profile["appearance"]}).to_string();
    fixture.api_success(port, &["profile", "appearance", &work, &appearance])?;
    fixture.api_success(port, &["profile", "appearance", &work, &appearance])?;
    let stale = json!({"appearance": {"icon": "terminal", "color": "#ef72a8"}, "appearance_observed": profile["appearance"]}).to_string();
    fixture.api_failure(port, &["profile", "appearance", &work, &stale], 4)?;
    fixture.api_success(port, &["profile", "layout", &work, r#"{"terminal_layout":{"terminal_layout_id":1},"terminal_layout_observed":{"terminal_layout_id":null}}"#])?;
    fixture.api_success(port, &["profile", "layout", &work, r#"{"terminal_layout":{"terminal_layout_id":null},"terminal_layout_observed":{"terminal_layout_id":1}}"#])?;
    fixture.api_success(port, &["profile", "tabs", "open", &work, "mimux"])?;
    let tabs = fixture.api_json(port, &["profile", "tabs", "list", &work])?;
    assert_eq!(
        tabs["tabs"],
        json!([{"project_id": "MUX", "session_name": "mimux"}])
    );
    fixture.api_success(port, &["profile", "tabs", "close", &work, "mimux"])?;
    assert_eq!(
        fixture.api_json(port, &["profile", "tabs", "list", &work])?["tabs"],
        json!([])
    );
    let stored = fixture.api_json(port, &["profile", "get", &work])?;
    assert_eq!(stored["file_filter"], "all_files");
    assert_eq!(
        stored["appearance"],
        json!({"icon": "heart", "color": "#628ee8"})
    );
    assert_eq!(stored["terminal_layout_id"], serde_json::Value::Null);
    drop(server);
    let restarted = fixture.start_server()?;
    assert_eq!(
        fixture.api_json(restarted.port, &["profile", "get", &work])?,
        stored
    );
    fixture.api_success(restarted.port, &["project", "delete", "MUX"])?;
    fixture.api_failure(restarted.port, &["project", "get", "MUX"], 6)?;
    assert_eq!(
        fixture.api_json(restarted.port, &["profile", "get", &work])?["projects"],
        json!(["APP"])
    );
    fixture.api_success(
        restarted.port,
        &["profile", "activate", &result_id(&initial)?],
    )?;
    fixture.api_success(restarted.port, &["profile", "delete", &work])?;
    fixture.api_failure(restarted.port, &["profile", "get", &work], 6)?;
    assert!(!fixture.systemctl_log.exists());
    Ok(())
}

#[test]
fn project_api_edits_persist_settings_and_require_rename_acknowledgements() -> TestResult {
    use serde_json::json;

    let fixture = Fixture::new()?;
    let server = fixture.start_server()?;
    let port = server.port;
    let directory = fixture.directory.path().join("project");
    fs::create_dir_all(&directory)?;
    let payload = json!({"id": "MUX", "display_name": "Mimux", "directory": directory, "mux_session_name": "mimux"}).to_string();
    fixture.api_success(port, &["project", "add", &payload])?;
    fixture.api_success(port, &["project", "edit", "MUX", r##"{"display_name":"Mimux","color":"#f47700","quick_read_mode":"exclude","viewable_extensions":[],"file_ignore_mode":"show_all","push_notifications":"disabled","terminal_layout":{"terminal_layout_id":1},"upload_directory":{"kind":"relative","path":"uploads"}}"##])?;
    fixture.api_success(port, &["project", "appearance", "MUX", r##"{"icon":"heart","color_override":"#628ee8","terminal_tab_title":"icon_project_name"}"##])?;
    let project = fixture.api_json(port, &["project", "get", "MUX"])?;
    assert_eq!(project["quick_read_mode"], "exclude");
    assert_eq!(project["viewable_extensions"], json!([]));
    assert_eq!(project["color"], "#f47700");
    assert_eq!(project["appearance"]["color_override"], "#628ee8");
    assert_eq!(
        project["appearance"]["terminal_tab_title"],
        "icon_project_name"
    );
    assert_eq!(project["terminal_layout"]["terminal_layout_id"], 1);
    fixture.api_success(
        port,
        &[
            "project",
            "edit",
            "MUX",
            r#"{"color":null,"terminal_layout":{"terminal_layout_id":null}}"#,
        ],
    )?;
    fixture.api_success(
        port,
        &[
            "project",
            "appearance",
            "MUX",
            r#"{"icon":"terminal","color_override":null,"terminal_tab_title":"session_name"}"#,
        ],
    )?;
    let rejected = fixture.api_failure(
        port,
        &[
            "project",
            "edit",
            "MUX",
            r#"{"mux_session_name":"mimux-next"}"#,
        ],
        4,
    )?;
    assert!(stderr(&rejected).contains("--acknowledge: mux_session_renamed"));
    assert_eq!(
        fixture.api_json(port, &["project", "get", "MUX"])?["mux_session_name"],
        "mimux"
    );
    fixture.api_success(
        port,
        &[
            "project",
            "edit",
            "MUX",
            r#"{"mux_session_name":"mimux-next"}"#,
            "--acknowledge",
            "mux_session_renamed",
        ],
    )?;
    drop(server);
    let restarted = fixture.start_server()?;
    let project = fixture.api_json(restarted.port, &["project", "get", "MUX"])?;
    assert_eq!(project["mux_session_name"], "mimux-next");
    assert_eq!(project["color"], serde_json::Value::Null);
    assert_eq!(
        project["terminal_layout"]["terminal_layout_id"],
        serde_json::Value::Null
    );
    assert_eq!(
        project["appearance"]["color_override"],
        serde_json::Value::Null
    );
    assert!(!fixture.systemctl_log.exists());
    Ok(())
}

fn write_executable(path: &Path, body: &str) -> std::io::Result<()> {
    fs::write(path, body)?;
    fs::set_permissions(path, fs::Permissions::from_mode(0o755))
}

#[test]
fn terminal_action_api_edits_use_the_observed_configuration() -> TestResult {
    use serde_json::json;

    let fixture = Fixture::new()?;
    let server = fixture.start_server()?;
    let port = server.port;
    let action = result_id(&fixture.api_json(port, &["terminal", "action", "add", r#"{"appearance":{"label":"List files","icon":"folder"},"definition":{"kind":"text","text":"ls","submit":true}}"#, "--json"])?)?;
    let original = fixture.api_json(port, &["terminal", "action", "get", &action])?;
    let edited = json!({"configuration": {"appearance": {"label": "Print directory", "icon": "terminal"}, "definition": {"kind": "text", "text": "pwd", "submit": true}}, "configuration_observed": original["configuration"]}).to_string();
    fixture.api_success(port, &["terminal", "action", "edit", &action, &edited])?;
    fixture.api_success(port, &["terminal", "action", "edit", &action, &edited])?;
    let mut stale: serde_json::Value = serde_json::from_str(&edited)?;
    stale["configuration"]["definition"]["text"] = json!("whoami");
    fixture.api_failure(
        port,
        &["terminal", "action", "edit", &action, &stale.to_string()],
        4,
    )?;
    drop(server);
    let server = fixture.start_server()?;
    assert_eq!(
        fixture.api_json(server.port, &["terminal", "action", "get", &action])?["configuration"]["definition"]
            ["text"],
        "pwd"
    );
    fixture.api_success(server.port, &["terminal", "action", "delete", &action])?;
    fixture.api_failure(server.port, &["terminal", "action", "get", &action], 6)?;
    Ok(())
}

#[test]
fn terminal_action_and_graph_api_commands_persist_configuration_and_placements() -> TestResult {
    use serde_json::json;

    let fixture = Fixture::new()?;
    let server = fixture.start_server()?;
    let port = server.port;
    let action = result_id(&fixture.api_json(port, &["terminal", "action", "add", r#"{"appearance":{"label":"List files","icon":"folder"},"definition":{"kind":"text","text":"ls","submit":true}}"#, "--json"])?)?;
    let action_id: i64 = action.parse()?;
    let keybar = result_id(&fixture.api_json(
        port,
        &[
            "terminal",
            "keybar",
            "add",
            &json!({"title": "Work keys", "actions": [action_id, 1]}).to_string(),
            "--json",
        ],
    )?)?;
    fixture.api_success(
        port,
        &[
            "terminal",
            "keybar",
            "edit",
            &keybar,
            &json!({"title": "Work keys updated", "actions": [1, action_id]}).to_string(),
        ],
    )?;
    assert_eq!(
        fixture.api_json(port, &["terminal", "keybar", "get", &keybar])?["actions"],
        json!([1, action_id])
    );
    let menu = result_id(&fixture.api_json(port, &["terminal", "menu", "add", &json!({"root_menu_id": 1, "menus": [{"id": 1, "label": "Work menu", "icon": "terminal", "entries": [{"action_id": action_id}, {"action_id": 1}]}]}).to_string(), "--json"])?)?;
    let mut graph = fixture.api_json(port, &["terminal", "menu", "get", &menu])?;
    graph
        .as_object_mut()
        .ok_or("graph is not an object")?
        .remove("id");
    graph["menus"][0]["label"] = json!("Work menu updated");
    fixture.api_success(
        port,
        &["terminal", "menu", "edit", &menu, &graph.to_string()],
    )?;
    let keybar_id: i64 = keybar.parse()?;
    let menu_id: i64 = menu.parse()?;
    fixture.api_success(
        port,
        &[
            "terminal",
            "action",
            "place",
            &action,
            &json!({"command_palette_menu_ids": [menu_id], "terminal_keybar_ids": [keybar_id]})
                .to_string(),
        ],
    )?;
    let placement = fixture.api_json(port, &["terminal", "action", "placements", &action])?;
    assert_eq!(
        placement["placement"],
        json!({"command_palette_menu_ids": [menu_id], "terminal_keybar_ids": [keybar_id]})
    );
    fixture.api_failure(port, &["terminal", "action", "delete", &action], 4)?;
    drop(server);
    let server = fixture.start_server()?;
    let port = server.port;
    assert_eq!(
        fixture.api_json(port, &["terminal", "action", "get", &action])?["configuration"]["definition"]
            ["text"],
        "ls"
    );
    let graph = fixture.api_json(port, &["terminal", "menu", "get", &menu])?;
    assert_eq!(graph["menus"][0]["label"], "Work menu updated");
    assert_eq!(
        fixture.api_json(port, &["terminal", "keybar", "get", &keybar])?["actions"],
        json!([1, action_id])
    );
    fixture.api_success(
        port,
        &[
            "terminal",
            "action",
            "place",
            &action,
            r#"{"command_palette_menu_ids":[],"terminal_keybar_ids":[]}"#,
        ],
    )?;
    assert_eq!(
        fixture.api_json(port, &["terminal", "action", "placements", &action])?["placement"],
        json!({"command_palette_menu_ids": [], "terminal_keybar_ids": []})
    );
    fixture.api_success(port, &["terminal", "menu", "delete", &menu])?;
    fixture.api_success(port, &["terminal", "keybar", "delete", &keybar])?;
    fixture.api_success(port, &["terminal", "action", "delete", &action])?;
    for (resource, id) in [("menu", &menu), ("keybar", &keybar), ("action", &action)] {
        fixture.api_failure(port, &["terminal", resource, "get", id], 6)?;
    }
    assert!(!fixture.systemctl_log.exists());
    Ok(())
}

#[test]
fn terminal_controls_and_layout_api_commands_persist_revisions_and_defaults() -> TestResult {
    use serde_json::json;

    let fixture = Fixture::new()?;
    let server = fixture.start_server()?;
    let port = server.port;
    let defaults = fixture.api_json(port, &["terminal", "layout", "get", "1"])?;
    let variant = json!({"viewport": {"width": 390, "height": 720}, "screen": {"width": 390, "height": 844}, "placements": [{"target": {"widget": "command_menu"}, "x": 20, "y": 20}]});
    let controls = result_id(&fixture.api_json(port, &["terminal", "controls", "add", &json!({"title": "Work controls", "variants": {"keyboard_hidden": variant, "keyboard_shown": variant}}).to_string(), "--json"])?)?;
    let snapshot = fixture.api_json(port, &["terminal", "controls", "get", &controls])?;
    let update = json!({"expected_revision": snapshot["revision"], "changes": {"title": "Work controls updated"}}).to_string();
    fixture.api_success(port, &["terminal", "controls", "edit", &controls, &update])?;
    fixture.api_failure(
        port,
        &["terminal", "controls", "edit", &controls, &update],
        4,
    )?;
    let appearances = fixture.api_json(port, &["terminal", "controls", "appearances"])?;
    let appearance = appearances
        .as_array()
        .ok_or("appearances is not an array")?
        .iter()
        .find(|appearance| appearance["target"]["widget"] == "command_menu")
        .ok_or("command menu appearance is missing")?;
    let update = json!({"target": appearance["target"], "expected_revision": appearance["revision"], "opacity_behavior": "translucent"}).to_string();
    fixture.api_success(port, &["terminal", "controls", "appearance", &update])?;
    fixture.api_success(port, &["terminal", "controls", "appearance", &update])?;
    let mut stale: serde_json::Value = serde_json::from_str(&update)?;
    stale["opacity_behavior"] = json!("opaque");
    fixture.api_failure(
        port,
        &["terminal", "controls", "appearance", &stale.to_string()],
        4,
    )?;
    let controls_id: i64 = controls.parse()?;
    let layout = result_id(&fixture.api_json(port, &["terminal", "layout", "add", &json!({"title": "Work layout", "icon": "terminal", "color": "#f47700", "cmd_palette_menu_id": defaults["configuration"]["cmd_palette_menu_id"], "terminal_keybar_id": defaults["configuration"]["terminal_keybar_id"], "terminal_controls_id": controls_id}).to_string(), "--json"])?)?;
    fixture.api_success(
        port,
        &[
            "terminal",
            "layout",
            "edit",
            &layout,
            r##"{"title":"Work layout updated","color":"#628ee8"}"##,
        ],
    )?;
    fixture.api_success(port, &["terminal", "layout", "default", &layout])?;
    let stored = fixture.api_json(port, &["terminal", "layout", "get", &layout])?;
    assert_eq!(stored["default"], true);
    assert_eq!(stored["configuration"]["title"], "Work layout updated");
    assert_eq!(stored["configuration"]["terminal_controls_id"], controls_id);
    fixture.api_failure(port, &["terminal", "layout", "delete", &layout], 4)?;
    let revision = fixture.api_json(port, &["terminal", "controls", "get", &controls])?["revision"]
        .to_string();
    fixture.api_failure(
        port,
        &[
            "terminal",
            "controls",
            "delete",
            &controls,
            "--expected-revision",
            &revision,
        ],
        4,
    )?;
    drop(server);
    let server = fixture.start_server()?;
    let port = server.port;
    assert_eq!(
        fixture.api_json(port, &["terminal", "layout", "get", &layout])?,
        stored
    );
    assert_eq!(
        fixture.api_json(port, &["terminal", "controls", "get", &controls])?["title"],
        "Work controls updated"
    );
    fixture.api_success(port, &["terminal", "layout", "default", "1"])?;
    fixture.api_success(port, &["terminal", "layout", "delete", &layout])?;
    fixture.api_success(
        port,
        &[
            "terminal",
            "controls",
            "delete",
            &controls,
            "--expected-revision",
            &revision,
        ],
    )?;
    for (resource, id) in [("layout", &layout), ("controls", &controls)] {
        fixture.api_failure(port, &["terminal", resource, "get", id], 6)?;
    }
    assert!(!fixture.systemctl_log.exists());
    Ok(())
}

#[test]
fn settings_and_push_api_commands_use_the_persisted_server_state() -> TestResult {
    use serde_json::json;

    let fixture = Fixture::new()?;
    let server = fixture.start_server()?;
    let port = server.port;
    fixture.api_success(port, &["settings", "file-icon-theme", "material"])?;
    fixture.api_success(
        port,
        &["settings", "terminal-tab-title", "name_and_terminal"],
    )?;
    fixture.api_success(port, &["setup"])?;
    fixture.api_success(port, &["settings", "autostart", "enable"])?;
    assert_eq!(
        fixture.api_json(port, &["settings", "get"])?["autostart_enabled"],
        true
    );
    fixture.api_success(port, &["settings", "autostart", "disable"])?;
    fixture.api_success(port, &["settings", "shell-lifecycle", "shell"])?;
    let settings = fixture.api_json(port, &["settings", "get"])?;
    assert_eq!(settings["file_icon_theme"], "material");
    assert_eq!(settings["terminal_tab_title_mode"], "name_and_terminal");
    assert_eq!(settings["configured_terminal_shell_lifecycle"], "shell");
    assert_eq!(settings["active_terminal_shell_lifecycle"], "shell");
    assert_eq!(
        fixture.count_rows("SELECT COUNT(*) FROM push_vapid_key")?,
        0
    );
    let key = fixture.api_json(port, &["push", "key"])?;
    assert_eq!(
        key["vapid_public_key"]
            .as_array()
            .ok_or("missing public key")?
            .len(),
        65
    );
    assert_eq!(
        fixture.count_rows("SELECT COUNT(*) FROM push_vapid_key")?,
        1
    );
    assert_eq!(fixture.api_json(port, &["push", "key"])?, key);
    let subscription = json!({"endpoint": "https://push.example.test/cli", "app_origin": format!("http://127.0.0.1:{port}"), "p256dh": key["vapid_public_key"], "auth": vec![1; 16]}).to_string();
    fixture.api_success(port, &["push", "register", &subscription])?;
    assert_eq!(
        fixture.count_rows("SELECT COUNT(*) FROM push_subscription")?,
        1
    );
    fixture.api_success(
        port,
        &["push", "unregister", "https://push.example.test/cli"],
    )?;
    assert_eq!(
        fixture.count_rows("SELECT COUNT(*) FROM push_subscription")?,
        0
    );
    drop(server);
    let server = fixture.start_server()?;
    assert_eq!(
        fixture.api_json(server.port, &["settings", "get"])?,
        settings
    );
    assert_eq!(fixture.api_json(server.port, &["push", "key"])?, key);
    assert!(fixture.systemctl_log.exists());
    Ok(())
}

#[test]
fn local_pairing_api_commands_issue_exchange_and_revoke_credentials() -> TestResult {
    use serde_json::json;

    let fixture = Fixture::new()?;
    let server = fixture.start_server()?;
    let port = server.port;
    let grant = fixture.api_json(port, &["pair", "--via", "local", "--json"])?;
    let credential = grant["url"]
        .as_str()
        .and_then(|url| url.split("#pair=").nth(1))
        .ok_or("pairing credential is absent")?;
    let pairing = json!({"credential": credential, "label": "CLI test"}).to_string();
    let device = fixture.api_json(port, &["devices", "pair", &pairing])?;
    assert!(
        device["cookie"]
            .as_str()
            .ok_or("missing device cookie")?
            .starts_with("mimux_session=")
    );
    assert_eq!(fixture.count_rows("SELECT COUNT(*) FROM paired_device")?, 1);
    let devices = fixture.api_json(port, &["devices", "list", "--json"])?;
    assert_eq!(devices["devices"][0]["device_id"], device["id"]);
    fixture.api_success(
        port,
        &[
            "devices",
            "revoke",
            device["id"].as_str().ok_or("missing device ID")?,
        ],
    )?;
    assert_eq!(fixture.count_rows("SELECT COUNT(*) FROM paired_device")?, 0);
    assert!(!fixture.systemctl_log.exists());
    Ok(())
}

#[test]
fn upload_and_session_api_commands_preserve_filesystem_and_process_semantics() -> TestResult {
    use serde_json::json;

    let fixture = Fixture::new()?;
    let server = fixture.start_server()?;
    let port = server.port;
    let source = fixture.directory.path().join("note.md");
    fs::write(&source, "CLI upload\n")?;
    let destination = fixture.directory.path().join("uploads");
    fs::create_dir_all(&destination)?;
    let uploaded = fixture.api_json(
        port,
        &[
            "file",
            "upload",
            source.to_str().ok_or("non-UTF8 source")?,
            "--to",
            destination.to_str().ok_or("non-UTF8 destination")?,
            "--json",
        ],
    )?;
    assert_eq!(
        fs::read_to_string(uploaded["path"].as_str().ok_or("missing upload path")?)?,
        "CLI upload\n"
    );
    fixture.api_failure(
        port,
        &[
            "file",
            "upload",
            source.to_str().ok_or("non-UTF8 source")?,
            "--to",
            destination.to_str().ok_or("non-UTF8 destination")?,
        ],
        4,
    )?;
    let directory = fixture.directory.path().join("project");
    fs::create_dir_all(&directory)?;
    let payload = json!({"id": "MUX", "display_name": "Mimux", "directory": directory, "mux_session_name": "mimux"}).to_string();
    fixture.api_success(port, &["project", "add", &payload])?;
    let destination = directory.join(".mimux/uploaded");
    let uploaded = fixture.api_json(
        port,
        &[
            "project",
            "upload",
            "MUX",
            source.to_str().ok_or("non-UTF8 source")?,
            "--to",
            destination.to_str().ok_or("non-UTF8 destination")?,
            "--json",
        ],
    )?;
    assert_eq!(
        fs::read_to_string(
            uploaded["path"]
                .as_str()
                .ok_or("missing project upload path")?
        )?,
        "CLI upload\n"
    );
    assert_eq!(
        fs::read_to_string(directory.join(".mimux/.gitignore"))?,
        "*\n"
    );
    fixture.api_failure(
        port,
        &[
            "project",
            "upload",
            "MUX",
            source.to_str().ok_or("non-UTF8 source")?,
            "--to",
            directory.to_str().ok_or("non-UTF8 directory")?,
        ],
        4,
    )?;
    fixture.api_success(port, &["project", "sessions", "MUX", "mimux", "mimux-1"])?;
    let check = fixture.api_json(port, &["terminal", "check", "mimux"])?;
    assert!(check["live"].is_boolean());
    fixture.api_failure(port, &["terminal", "delete", "missing"], 6)?;
    assert!(!fixture.systemctl_log.exists());
    Ok(())
}

#[test]
fn project_uploads_read_standard_input_into_the_current_destination() -> TestResult {
    use serde_json::json;

    let fixture = Fixture::new()?;
    let server = fixture.start_server()?;
    let port = server.port;
    let directory = fixture.directory.path().join("project");
    fs::create_dir_all(&directory)?;
    let payload = json!({"id": "MUX", "display_name": "Mimux", "directory": directory, "mux_session_name": "mimux"}).to_string();
    fixture.api_success(port, &["project", "add", &payload])?;
    let uploaded = fixture.api_command_with_input(
        port,
        &[
            "project",
            "upload",
            "MUX",
            "-",
            "--name=-piped.md",
            "--json",
        ],
        b"piped upload\n",
    )?;
    assert!(uploaded.status.success(), "{}", stderr(&uploaded));
    assert_eq!(uploaded.stderr, b"");
    let uploaded: serde_json::Value = serde_json::from_slice(&uploaded.stdout)?;
    let path = directory.join(".mimux/uploaded/-piped.md");
    assert_eq!(uploaded, json!({"path": path, "size_bytes": 13}));
    assert_eq!(fs::read_to_string(path)?, "piped upload\n");
    Ok(())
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
    /// Names the machine under `[remote]`, which the server refuses to start without.
    fn name_machine(&self) -> TestResult {
        let config = match fs::read_to_string(&self.config) {
            Ok(config) => config,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(error) => return Err(error.into()),
        };
        if !config.contains("[remote]") {
            fs::create_dir_all(self.config.parent().ok_or("config has no parent")?)?;
            fs::write(
                &self.config,
                format!("[remote]\nname = \"test-host\"\n\n{config}"),
            )?;
        }
        Ok(())
    }

    fn start_server(&self) -> TestResult<RunningServer> {
        use std::io::{BufRead as _, Read as _};
        self.name_machine()?;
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
fn apps_list_reports_each_configured_app_through_the_running_server() -> TestResult {
    let fixture = Fixture::new()?;
    let ready = fixture.directory.path().join("ready.sock");
    let _listener = std::os::unix::net::UnixListener::bind(&ready)?;
    fs::create_dir_all(fixture.config.parent().ok_or("config has no parent")?)?;
    fs::write(
        &fixture.config,
        format!(
            "[[apps]]\nid = \"notes\"\nname = \"Notes\"\nsocket = \"{}\"\n\n\
             [[apps]]\nid = \"board\"\nname = \"Board\"\nsocket = \"{}\"\n\
             start = [\"board\", \"serve\"]\n",
            ready.display(),
            fixture.directory.path().join("board.sock").display()
        ),
    )?;
    let server = fixture.start_server()?;

    let report = fixture.api_json(server.port, &["apps", "list", "--json"])?;

    assert_eq!(
        report,
        serde_json::json!({
            "schema_version": 1,
            "apps": [
                {"id": "notes", "name": "Notes", "state": "ready", "start_command": null},
                {"id": "board", "name": "Board", "state": "stopped", "start_command": ["board", "serve"]},
            ],
        })
    );
    let listed = fixture.api_command(server.port, &["apps", "list"])?;
    assert_eq!(
        String::from_utf8(listed.stdout)?,
        "notes :: Notes (ready)\nboard :: Board (stopped)\n"
    );
    Ok(())
}

#[test]
fn monitor_commands_start_report_stop_and_wait_through_the_running_server() -> TestResult {
    let fixture = Fixture::new()?;
    let server = fixture.start_server()?;
    let too_short = fixture.api_failure(server.port, &["monitor", "start", "--for", "10s"], 2)?;
    assert!(stderr(&too_short).contains("1 minute to 24 hours"));

    let started = fixture.api_json(
        server.port,
        &[
            "monitor", "start", "--for", "1m", "--every", "5s", "--label", "check", "--json",
        ],
    )?;
    let monitor = &started["monitor"];
    let id = monitor["id"]
        .as_str()
        .ok_or("the started monitor has no ID")?;
    assert_eq!(monitor["state"], "running");
    assert_eq!(monitor["label"], "check");
    assert_eq!(monitor["interval_seconds"], 5);

    let report = fixture.api_command(server.port, &["monitor", "report", id])?;
    assert!(report.status.success(), "{}", stderr(&report));
    let text = String::from_utf8(report.stdout)?;
    assert!(
        text.starts_with(&format!("monitor: {id} running \"check\" started ")),
        "{text}"
    );
    let report = fixture.api_json(server.port, &["monitor", "report", id, "--json"])?;
    assert_eq!(report["schema_version"], 1);
    assert_eq!(report["report"]["monitor"]["id"], id);

    let stopped = fixture.api_command(server.port, &["monitor", "stop", id])?;
    assert_eq!(
        String::from_utf8(stopped.stdout)?,
        format!("Stopped: {id}\n")
    );
    let waited = fixture.api_command(server.port, &["monitor", "wait", id])?;
    assert_eq!(waited.status.code(), Some(3), "{}", stderr(&waited));
    assert!(String::from_utf8(waited.stdout)?.starts_with(&format!("{id} stopped \"check\"")),);
    fixture.api_failure(server.port, &["monitor", "stop", id], 4)?;
    let listed = fixture.api_json(server.port, &["monitor", "list", "--json"])?;
    assert_eq!(listed["monitors"][0]["state"], "stopped");
    Ok(())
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
