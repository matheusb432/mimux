use std::{
    io,
    path::{Path, PathBuf},
    process::{Command, Output},
    time::Duration,
};

use mimux_models::{MachineName, connections::ConfiguredServerPort};
use mimux_native_service::{MimuxService, ServiceStatus};
use sqlx::{
    Connection as _, SqliteConnection,
    sqlite::{SqliteConnectOptions, SqliteJournalMode},
};

use crate::{
    config::{UserConfig, database_path},
    error::Error,
    output::Outcome,
};

const SERVER_BINARY: &str = "mimux-server";

#[cfg(windows)]
const SERVER_FILE_NAME: &str = "mimux-server.exe";
#[cfg(not(windows))]
const SERVER_FILE_NAME: &str = SERVER_BINARY;

pub async fn setup(
    port: ConfiguredServerPort,
    configuration: &mut UserConfig,
    requested_name: Option<MachineName>,
) -> Result<Outcome, Error> {
    let runtime = Runtime::locate()?;
    runtime.validate()?;
    let machine_name = crate::machine_name::choose_for(configuration, requested_name)?;
    let database_path = database_path()?;
    let settings = setup_settings(&database_path).await?;
    match settings.terminal_shell_lifecycle.as_str() {
        // A database the server has not migrated yet can hold `zellij`, which it migrates to tmux.
        "tmux" | "zellij" => require_multiplexer("tmux", "-V")?,
        "herdr-core" => require_multiplexer("hc", "--version")?,
        _ => {}
    }

    let service = MimuxService::new(&runtime.server, port.get());
    let status = MimuxService::status().map_err(|error| native_service_error(&error))?;
    if status == ServiceStatus::Running {
        MimuxService::stop().map_err(|error| native_service_error(&error))?;
    }

    configuration.save_server_port(port)?;
    crate::machine_name::save(configuration, &machine_name)?;
    if status != ServiceStatus::NotInstalled {
        MimuxService::unregister().map_err(|error| native_service_error(&error))?;
    }
    service
        .register(settings.autostart_enabled)
        .map_err(|error| native_service_error(&error))?;

    let autostart = if settings.autostart_enabled {
        "enabled"
    } else {
        "disabled"
    };

    Ok(Outcome::success(format!(
        "Mimux setup complete.\nConfiguration: {}\n{machine_name}\nService: registered and stopped\nAutostart: {autostart}\nNext: mimux up",
        configuration.path().display(),
    )))
}

pub fn up() -> Result<Outcome, Error> {
    match MimuxService::status().map_err(|error| native_service_error(&error))? {
        ServiceStatus::NotInstalled => Err(Error::Unavailable(
            "the Mimux user service is not registered; run `mimux setup` first".to_owned(),
        )),
        ServiceStatus::Running => Ok(Outcome::success("Mimux service is already running")),
        ServiceStatus::Stopped => {
            MimuxService::start().map_err(|error| native_service_error(&error))?;
            Ok(Outcome::success("Mimux service started"))
        }
    }
}

pub fn down() -> Result<Outcome, Error> {
    match MimuxService::status().map_err(|error| native_service_error(&error))? {
        ServiceStatus::NotInstalled => Ok(Outcome::success(
            "Mimux service is not registered; nothing to stop",
        )),
        ServiceStatus::Stopped => Ok(Outcome::success("Mimux service is already stopped")),
        ServiceStatus::Running => {
            MimuxService::stop().map_err(|error| native_service_error(&error))?;
            Ok(Outcome::success("Mimux service stopped"))
        }
    }
}

pub async fn set_autostart(port: ConfiguredServerPort, enabled: bool) -> Result<Outcome, Error> {
    let runtime = Runtime::locate()?;
    require_binary_version(&runtime.server, SERVER_BINARY)?;
    let service = MimuxService::new(&runtime.server, port.get());
    set_autostart_consistently(&database_path()?, &service, enabled).await?;
    let state = if enabled { "enabled" } else { "disabled" };
    Ok(Outcome::success(format!("Mimux autostart {state}")))
}

async fn set_autostart_consistently(
    database_path: &Path,
    service: &MimuxService,
    enabled: bool,
) -> Result<(), Error> {
    let mut connection = connect_database(database_path).await?;
    let mut transaction = connection
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(|error| database_error("serializing the autostart setting change", &error))?;
    let previous: bool = sqlx::query_scalar(
        "SELECT autostart_enabled FROM system_settings WHERE system_settings_id = 1",
    )
    .fetch_optional(&mut *transaction)
    .await
    .map_err(|error| database_error("reading the current autostart setting", &error))?
    .ok_or_else(|| Error::Unexpected("global system settings row is missing".to_owned()))?;

    service
        .set_autostart(enabled)
        .map_err(|error| native_service_error(&error))?;
    let save = sqlx::query(
        "UPDATE system_settings SET autostart_enabled = ?1 WHERE system_settings_id = 1",
    )
    .bind(enabled)
    .execute(&mut *transaction)
    .await
    .map_err(|error| database_error("saving the autostart setting", &error))
    .and_then(|result| {
        (result.rows_affected() == 1)
            .then_some(())
            .ok_or_else(|| Error::Unexpected("global system settings row is missing".to_owned()))
    });
    if let Err(error) = save {
        return Err(restore_after_persistence_failure(service, previous, error));
    }
    if let Err(error) = transaction
        .commit()
        .await
        .map_err(|error| database_error("committing the autostart setting", &error))
    {
        return Err(restore_after_persistence_failure(service, previous, error));
    }
    Ok(())
}

async fn setup_settings(database_path: &Path) -> Result<SetupSettings, Error> {
    if !database_path.try_exists().map_err(|error| {
        Error::Unexpected(format!(
            "checking the Mimux database path `{}` failed: {error}",
            database_path.display()
        ))
    })? {
        return Ok(SetupSettings::default());
    }
    let mut connection = connect_database(database_path).await?;
    let columns: Vec<String> =
        sqlx::query_scalar("SELECT name FROM pragma_table_info('system_settings')")
            .fetch_all(&mut connection)
            .await
            .map_err(|error| database_error("inspecting the system settings schema", &error))?;
    if !columns
        .iter()
        .any(|column| column == "terminal_shell_lifecycle")
    {
        return Ok(SetupSettings::default());
    }
    let terminal_shell_lifecycle: String = sqlx::query_scalar(
        "SELECT terminal_shell_lifecycle FROM system_settings WHERE system_settings_id = 1",
    )
    .fetch_optional(&mut connection)
    .await
    .map_err(|error| database_error("reading the terminal shell lifecycle", &error))?
    .ok_or_else(|| Error::Unexpected("global system settings row is missing".to_owned()))?;
    let autostart_enabled = if columns.iter().any(|column| column == "autostart_enabled") {
        sqlx::query_scalar(
            "SELECT autostart_enabled FROM system_settings WHERE system_settings_id = 1",
        )
        .fetch_optional(&mut connection)
        .await
        .map_err(|error| database_error("reading the autostart setting", &error))?
        .ok_or_else(|| Error::Unexpected("global system settings row is missing".to_owned()))?
    } else {
        false
    };
    Ok(SetupSettings {
        terminal_shell_lifecycle,
        autostart_enabled,
    })
}

struct SetupSettings {
    terminal_shell_lifecycle: String,
    autostart_enabled: bool,
}

impl Default for SetupSettings {
    fn default() -> Self {
        Self {
            terminal_shell_lifecycle: "shell".to_owned(),
            autostart_enabled: false,
        }
    }
}

async fn connect_database(path: &Path) -> Result<SqliteConnection, Error> {
    SqliteConnection::connect_with(
        &SqliteConnectOptions::new()
            .filename(path)
            .create_if_missing(false)
            .foreign_keys(true)
            .busy_timeout(Duration::from_secs(5))
            .journal_mode(SqliteJournalMode::Wal),
    )
    .await
    .map_err(|error| database_error("opening the Mimux database", &error))
}

fn restore_after_persistence_failure(
    service: &MimuxService,
    previous: bool,
    persistence: Error,
) -> Error {
    match service.set_autostart(previous) {
        Ok(()) => persistence,
        Err(restore) => Error::Unexpected(format!(
            "{persistence}; restoring the previous native autostart state also failed: {restore}"
        )),
    }
}

pub(crate) fn native_service_error(error: &mimux_native_service::Error) -> Error {
    Error::Unavailable(error.to_string())
}

fn database_error(action: &str, error: &sqlx::Error) -> Error {
    Error::Unexpected(format!("{action} failed: {error}"))
}

struct Runtime {
    server: PathBuf,
}

impl Runtime {
    fn locate() -> Result<Self, Error> {
        let executable = std::env::current_exe().map_err(|error| {
            Error::Unexpected(format!(
                "locating the installed `mimux` executable failed: {error}"
            ))
        })?;
        let directory = executable.parent().ok_or_else(|| {
            Error::Unexpected("the installed `mimux` executable has no parent directory".to_owned())
        })?;
        Ok(Self {
            server: directory.join(SERVER_FILE_NAME),
        })
    }

    fn validate(&self) -> Result<(), Error> {
        require_binary_version(&self.server, SERVER_BINARY)
    }
}

pub(crate) fn installed_server() -> Result<PathBuf, Error> {
    let runtime = Runtime::locate()?;
    runtime.validate()?;
    Ok(runtime.server)
}

fn require_binary_version(path: &Path, name: &str) -> Result<(), Error> {
    let output = command_output(path, &["--version"])?;
    let expected = format!("{name} {}", env!("CARGO_PKG_VERSION"));
    if !output.status.success() {
        return Err(Error::Unavailable(format!(
            "`{}` could not report its version: {}",
            path.display(),
            diagnostic(&output)
        )));
    }
    if String::from_utf8_lossy(&output.stdout).trim() != expected {
        return Err(Error::Unavailable(format!(
            "`{}` does not match mimux {}",
            path.display(),
            env!("CARGO_PKG_VERSION")
        )));
    }
    Ok(())
}

/// Requires `program` to report its own name followed by a version.
fn require_multiplexer(program: &str, version_flag: &str) -> Result<(), Error> {
    let output = command_output(Path::new(program), &[version_flag])?;
    let version = String::from_utf8_lossy(&output.stdout);
    if !output.status.success() || !version.trim().starts_with(&format!("{program} ")) {
        return Err(Error::Unavailable(format!(
            "`{program} {version_flag}` did not report a usable {program} installation: {}",
            diagnostic(&output)
        )));
    }
    Ok(())
}

fn command_output(program: &Path, arguments: &[&str]) -> Result<Output, Error> {
    Command::new(program)
        .args(arguments)
        .output()
        .map_err(|error| {
            if error.kind() == io::ErrorKind::NotFound {
                Error::Unavailable(format!(
                    "`{}` is not installed or executable",
                    program.display()
                ))
            } else {
                Error::Unexpected(format!("running `{}` failed: {error}", program.display()))
            }
        })
}

fn diagnostic(output: &Output) -> String {
    let stderr = String::from_utf8_lossy(&output.stderr);
    if !stderr.trim().is_empty() {
        return stderr.trim().to_owned();
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    if !stdout.trim().is_empty() {
        return stdout.trim().to_owned();
    }
    format!("process exited with {}", output.status)
}
