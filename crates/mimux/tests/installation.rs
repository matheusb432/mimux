#![cfg(target_os = "linux")]

//! Drives the installed `mimux` CLI and mimux-server with a disposable configuration, a migrated
//! database, and a stand-in `systemctl`.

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
    home: PathBuf,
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
            home,
            bin_directory,
            directory,
        };
        fs::create_dir_all(&fixture.bin_directory)?;
        fs::create_dir_all(&fixture.home)?;
        fixture.write_executable(
            "tmux",
            "#!/bin/sh\n[ \"$*\" = \"-V\" ] && { printf 'tmux 3.5a\\n'; exit 0; }\nexit 64\n",
        )?;
        fixture.write_executable("systemctl", SYSTEMCTL_FIXTURE)?;
        // A server reads whether Tailscale Serve maps it, which would reach this machine's tailnet.
        fixture.write_executable("tailscale", "#!/bin/sh\nexit 1\n")?;
        Ok(fixture)
    }

    fn run(&self, executable: &Path, arguments: &[&str]) -> TestResult<Output> {
        Ok(self.command(executable)?.args(arguments).output()?)
    }

    /// Runs `executable` with an environment of the fixture's own: its home and `XDG_*` folders,
    /// no session bus and a system bus address with no bus behind it, and `PATH` searching the
    /// stand-ins before this machine's tools.
    fn command(&self, executable: &Path) -> TestResult<Command> {
        let mut command = Command::new(executable);
        command
            .env_clear()
            .env("PATH", self.path()?)
            .env("HOME", &self.home)
            .env("XDG_CONFIG_HOME", &self.xdg_config_home)
            .env("XDG_DATA_HOME", &self.data_home)
            .env("XDG_STATE_HOME", self.directory.path().join("state"))
            .env("XDG_CACHE_HOME", self.directory.path().join("cache"))
            .env("XDG_RUNTIME_DIR", self.directory.path().join("xdg-runtime"))
            .env(
                "DBUS_SYSTEM_BUS_ADDRESS",
                format!(
                    "unix:path={}",
                    self.directory.path().join("no-system-bus").display()
                ),
            )
            .env("MIMUX_CONFIG", &self.config)
            .env("MIMUX_TEST_SERVICE_STATE", &self.service_state)
            .env("MIMUX_TEST_SYSTEMCTL_LOG", &self.systemctl_log)
            .env(
                "MIMUX_RUNTIME_DIR",
                self.directory.path().join("mimux-runtime"),
            );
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

    fn execute_sql(&self, statement: &str) -> TestResult {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?
            .block_on(async {
                let mut connection = sqlx::SqliteConnection::connect_with(
                    &SqliteConnectOptions::new()
                        .filename(self.database_path())
                        .create_if_missing(false),
                )
                .await?;
                sqlx::raw_sql(sqlx::AssertSqlSafe(statement.to_owned()))
                    .execute(&mut connection)
                    .await
            })?;
        Ok(())
    }

    fn write_executable(&self, name: &str, body: &str) -> std::io::Result<()> {
        write_executable(&self.bin_directory.join(name), body)
    }

    /// A directory holding only the programs the stand-ins run, for a `PATH` that reaches no
    /// other program of this machine's.
    fn tools(&self) -> TestResult<PathBuf> {
        let tools = self.directory.path().join("tools");
        if !tools.exists() {
            fs::create_dir_all(&tools)?;
            for tool in ["cat", "cp", "dirname"] {
                let path = ["/usr/bin", "/bin"]
                    .into_iter()
                    .map(|directory| Path::new(directory).join(tool))
                    .find(|path| path.exists())
                    .ok_or_else(|| format!("this machine has no {tool}"))?;
                std::os::unix::fs::symlink(path, tools.join(tool))?;
            }
        }
        Ok(tools)
    }

    fn path(&self) -> Result<OsString, std::env::JoinPathsError> {
        std::env::join_paths(std::iter::once(self.bin_directory.clone()).chain(
            std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()),
        ))
    }
}

fn result_id(record: &serde_json::Value) -> TestResult<String> {
    Ok(record["id"]
        .as_i64()
        .ok_or("mutation response omitted its ID")?
        .to_string())
}

fn unused_port() -> TestResult<u16> {
    Ok(std::net::TcpListener::bind("127.0.0.1:0")?
        .local_addr()?
        .port())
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

/// Runs the registered unit's `ExecStart` as `systemctl` would, in a directory beside the service
/// state, with no session or system bus, display, runtime directory, or tmux of the user's.
const SYSTEMCTL_SERVICE_FIXTURE: &str = r#"#!/bin/sh
set -eu
printf '%s\n' "$*" >> "$MIMUX_TEST_SYSTEMCTL_LOG"
unit="$XDG_CONFIG_HOME/systemd/user/mimux.service"
service="$(dirname "$MIMUX_TEST_SERVICE_STATE")/service"
pid_file="$service/server.pid"
running() { [ -f "$pid_file" ] && kill -0 "$(cat "$pid_file")" 2>/dev/null; }
case "$*" in
  '--user status mimux')
    [ -f "$unit" ] || exit 4
    running && exit 0
    exit 3
    ;;
  '--user start mimux')
    running && exit 0
    mkdir -p "$service/cache" "$service/tmux"
    mkdir -p -m 700 "$service/runtime"
    eval "set -- $(sed -n 's/^ExecStart=//p' "$unit")"
    env -u DISPLAY -u WAYLAND_DISPLAY \
      DBUS_SESSION_BUS_ADDRESS="unix:path=$service/no-bus" \
      DBUS_SYSTEM_BUS_ADDRESS="unix:path=$service/no-bus" \
      XDG_RUNTIME_DIR="$service/runtime" XDG_CACHE_HOME="$service/cache" \
      TMUX_TMPDIR="$service/tmux" \
      "$@" >>"$service/server.log" 2>&1 </dev/null &
    printf '%s\n' "$!" > "$pid_file"
    ;;
  '--user stop mimux')
    if running; then
      pid="$(cat "$pid_file")"
      kill "$pid"
      for attempt in $(seq 1 100); do kill -0 "$pid" 2>/dev/null || break; sleep 0.1; done
      # systemd kills a unit that outlives its stop timeout.
      if kill -0 "$pid" 2>/dev/null; then kill -KILL "$pid"; fi
    fi
    rm -f "$pid_file"
    ;;
  '--user disable '*) ;;
  '--user enable '*) ;;
  '--user daemon-reload') ;;
  *) printf 'unexpected systemctl arguments: %s\n' "$*" >&2; exit 64 ;;
esac
"#;

const SERVER_READY_PREFIX: &str = "mimux-server up: http://";

/// The server the stand-in service started, which dropping kills.
struct ServiceProcess {
    directory: PathBuf,
}

impl ServiceProcess {
    fn announced_ready(&self) -> bool {
        self.log()
            .lines()
            .any(|line| line.starts_with(SERVER_READY_PREFIX))
    }

    fn log(&self) -> String {
        fs::read_to_string(self.directory.join("server.log")).unwrap_or_default()
    }
}

impl Drop for ServiceProcess {
    fn drop(&mut self) {
        if let Ok(pid) = fs::read_to_string(self.directory.join("server.pid")) {
            let _ = Command::new("kill").args(["-KILL", pid.trim()]).status();
        }
    }
}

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
    /// Has the stand-in `systemctl` run the server the registered unit names.
    fn run_service_units(&self) -> TestResult<ServiceProcess> {
        self.write_executable("systemctl", SYSTEMCTL_SERVICE_FIXTURE)?;
        Ok(ServiceProcess {
            directory: self.directory.path().join("service"),
        })
    }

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
            .strip_prefix(SERVER_READY_PREFIX)
            .and_then(|line| line.split_whitespace().next())
            .ok_or("server startup address is absent")?
            .parse()?;
        server.port = address.port();
        Ok(server)
    }
}

mod data_import;
mod doctor;
mod profiles;
mod project_checkouts;
mod project_delivery;
mod projects;
mod running_server;
mod service;
mod settings_and_pairing;
mod terminal_configuration;
mod uninstall;
mod uploads_and_sessions;
