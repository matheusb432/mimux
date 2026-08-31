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
fn setup_requires_tmux_only_when_the_existing_database_selects_it() -> TestResult {
    let fixture = Fixture::new()?;
    let mimux = Path::new(env!("CARGO_BIN_EXE_mimux"));
    assert!(fixture.run(mimux, &["setup"])?.status.success());
    fixture.migrate_database()?;
    fixture.set_terminal_shell_lifecycle("tmux")?;
    fixture.write_executable("tmux", "#!/bin/sh\nexit 64\n")?;

    let output = fixture.run(mimux, &["setup"])?;

    assert_eq!(output.status.code(), Some(5), "{}", stderr(&output));
    assert!(stderr(&output).contains("tmux -V"));
    assert_eq!(fixture.system_settings()?, ("tmux".to_owned(), false));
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
