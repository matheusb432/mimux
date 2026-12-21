use std::{
    io,
    path::{Path, PathBuf},
    time::Duration,
};

use mimux_models::{
    MachineName,
    connections::ConfiguredServerPort,
    system_settings::{TerminalMultiplexer, TerminalShellLifecycle},
};
use mimux_native_service::{MimuxService, ServiceStatus};
use sqlx::{
    Connection as _, SqliteConnection,
    sqlite::{SqliteConnectOptions, SqliteJournalMode},
};

use crate::{
    config::{UserConfig, database_path},
    error::Error,
    output::Outcome,
    process::{self, CommandOutput, CommandRunner},
};

mod first_run;

const SERVER_BINARY: &str = "mimux-server";
/// Bounds each `--version` call that checks an executable Mimux runs, so a hung one fails the
/// check rather than hanging setup or `mimux doctor`.
const VERSION_PROBE_DURATION_MAX: Duration = Duration::from_secs(10);

#[cfg(windows)]
const SERVER_FILE_NAME: &str = "mimux-server.exe";
#[cfg(not(windows))]
const SERVER_FILE_NAME: &str = SERVER_BINARY;

async fn prepare_setup(
    database: &Path,
    interactive: bool,
) -> Result<(SetupSettings, Option<mimux_wire::first_run::FirstRun>), Error> {
    if let Some(settings) = setup_settings(database).await? {
        if let Some(multiplexer) = settings.multiplexer {
            require_multiplexer(multiplexer)?;
        }
        return Ok((settings, None));
    }
    let choices = first_run::choose(database, interactive)?;
    let settings = SetupSettings {
        multiplexer: choices.lifecycle.multiplexer(),
        autostart_enabled: false,
    };
    Ok((settings, Some(choices)))
}

pub async fn setup(
    port: ConfiguredServerPort,
    configuration: &mut UserConfig,
    requested_name: Option<MachineName>,
    non_interactive: bool,
) -> Result<Outcome, Error> {
    let runtime = Runtime::locate()?;
    runtime.validate()?;
    let machine_name = crate::machine_name::choose_for(configuration, requested_name)?;
    let database_path = database_path()?;
    let interactive = first_run::interactive(non_interactive);
    let (settings, first_run) = prepare_setup(&database_path, interactive).await?;
    #[cfg(unix)]
    let install_bindings = interactive
        && settings.multiplexer == Some(TerminalMultiplexer::Tmux)
        && first_run::offer_tmux_bindings()?;
    let autostart_enabled = settings.autostart_enabled;

    let service = MimuxService::new(&runtime.server, port.get());
    let status = MimuxService::status().map_err(|error| native_service_error(&error))?;
    if status == ServiceStatus::Running {
        MimuxService::stop().map_err(|error| native_service_error(&error))?;
    }

    configuration.save_server_port(port)?;
    crate::machine_name::save(configuration, &machine_name)?;
    let mut setup_report = String::new();
    if let Some(choices) = first_run {
        first_run::save(&database_path, &choices)?;
        setup_report = format!(
            "First start: {} terminals, Default profile\n",
            choices.lifecycle.as_str()
        );
    }
    if status != ServiceStatus::NotInstalled {
        MimuxService::unregister().map_err(|error| native_service_error(&error))?;
    }
    service
        .register(autostart_enabled)
        .map_err(|error| native_service_error(&error))?;

    #[cfg(unix)]
    if install_bindings {
        match crate::tmux::install::install() {
            Ok(report) => {
                setup_report.push_str(&report);
                setup_report.push('\n');
            }
            Err(error) => eprintln!("Could not install the optional tmux bindings: {error}"),
        }
    }

    let autostart = if autostart_enabled {
        "enabled"
    } else {
        "disabled"
    };

    // Agents report from the panes of a multiplexer, so plain shells show none.
    let unreported = if settings.multiplexer.is_some() {
        crate::agents::install::unreported_harnesses()
    } else {
        Vec::new()
    };
    let agents_step = if unreported.is_empty() {
        String::new()
    } else {
        format!(
            "\nTo see {} in Mimux: mimux agents install",
            unreported.join(" and ")
        )
    };

    Ok(Outcome::success(format!(
        "Mimux setup complete.\nConfiguration: {}\n{machine_name}\n{setup_report}Service: registered and stopped\nAutostart: {autostart}\nNext: mimux up{agents_step}",
        configuration.path().display(),
    )))
}

/// Starts Mimux as [`up`] does and names the next step while no device is paired.
pub async fn up_with_next_step() -> Result<Outcome, Error> {
    let unpaired = has_no_paired_device().await;
    let mut outcome = up()?;
    if unpaired {
        outcome
            .stdout
            .push_str("Next: `mimux connect` opens Mimux in your browser and pairs your phone.\n");
    }
    Ok(outcome)
}

/// Whether nothing is paired yet, false when the database cannot tell.
async fn has_no_paired_device() -> bool {
    let Ok(path) = database_path() else {
        return false;
    };
    if matches!(path.try_exists(), Ok(false)) {
        return true;
    }
    let Ok(mut connection) = connect_database(&path).await else {
        return false;
    };
    let paired: Result<bool, sqlx::Error> =
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM paired_device)")
            .fetch_one(&mut connection)
            .await;
    matches!(paired, Ok(false))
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
    runtime.validate()?;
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

async fn setup_settings(database_path: &Path) -> Result<Option<SetupSettings>, Error> {
    if !database_path.try_exists().map_err(|error| {
        Error::Unexpected(format!(
            "checking the Mimux database path `{}` failed: {error}",
            database_path.display()
        ))
    })? {
        return Ok(None);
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
        return Ok(Some(SetupSettings::default()));
    }
    let saved_lifecycle: String = sqlx::query_scalar(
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
    Ok(Some(SetupSettings {
        multiplexer: lifecycle_multiplexer(&saved_lifecycle),
        autostart_enabled,
    }))
}

#[derive(Default)]
struct SetupSettings {
    multiplexer: Option<TerminalMultiplexer>,
    autostart_enabled: bool,
}

/// The multiplexer a saved `terminal_shell_lifecycle` runs terminals in; none for direct shells
/// or a lifecycle this build does not know.
fn lifecycle_multiplexer(saved: &str) -> Option<TerminalMultiplexer> {
    TerminalShellLifecycle::try_from(saved)
        .ok()
        .and_then(TerminalShellLifecycle::multiplexer)
}

/// The program that runs `multiplexer`'s terminals.
pub(crate) const fn multiplexer_program(multiplexer: TerminalMultiplexer) -> &'static str {
    match multiplexer {
        TerminalMultiplexer::Tmux => "tmux",
        TerminalMultiplexer::HerdrCore => "hc",
    }
}

const fn multiplexer_version_flag(multiplexer: TerminalMultiplexer) -> &'static str {
    match multiplexer {
        TerminalMultiplexer::Tmux => "-V",
        TerminalMultiplexer::HerdrCore => "--version",
    }
}

/// The multiplexer selected in the database or, before it exists, by setup.
pub(crate) async fn saved_multiplexer(
    database_path: &Path,
) -> Result<Option<TerminalMultiplexer>, Error> {
    match setup_settings(database_path).await? {
        Some(settings) => Ok(settings.multiplexer),
        None => Ok(first_run::pending(database_path)?.and_then(|run| run.lifecycle.multiplexer())),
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

    fn validate(&self) -> Result<(), ServerExecutableError> {
        let output = command_output(&self.server, &["--version"])
            .map_err(ServerExecutableError::Unrunnable)?;
        if !output.status.success() {
            return Err(ServerExecutableError::VersionUnreported {
                path: self.server.clone(),
                diagnostic: output.diagnostic(),
            });
        }
        if crate::cli::reported_release(SERVER_BINARY, &output.stdout)
            != Some(env!("CARGO_PKG_VERSION"))
        {
            return Err(ServerExecutableError::Mismatched {
                path: self.server.clone(),
            });
        }
        Ok(())
    }
}

/// Why the `mimux-server` beside this `mimux` cannot serve it.
#[derive(Debug, thiserror::Error)]
pub(crate) enum ServerExecutableError {
    #[error(transparent)]
    Unrunnable(Error),
    #[error("`{}` could not report its version: {diagnostic}", path.display())]
    VersionUnreported { path: PathBuf, diagnostic: String },
    #[error("`{}` does not match mimux {}", path.display(), env!("CARGO_PKG_VERSION"))]
    Mismatched { path: PathBuf },
}

impl From<ServerExecutableError> for Error {
    fn from(error: ServerExecutableError) -> Self {
        match error {
            ServerExecutableError::Unrunnable(error) => error,
            ServerExecutableError::VersionUnreported { .. } => Self::Unavailable(error.to_string()),
            ServerExecutableError::Mismatched { .. } => Self::Unavailable(format!(
                "{error}; `mimux doctor` says how to install matching builds"
            )),
        }
    }
}

/// The `mimux-server` beside this `mimux`, whatever it reports.
pub(crate) fn server_beside_this_executable() -> Result<PathBuf, Error> {
    Ok(Runtime::locate()?.server)
}

pub(crate) fn installed_server() -> Result<PathBuf, Error> {
    Ok(server_executable()?)
}

/// The `mimux-server` beside this `mimux`, once it reports this build's version.
pub(crate) fn server_executable() -> Result<PathBuf, ServerExecutableError> {
    let runtime = Runtime::locate().map_err(ServerExecutableError::Unrunnable)?;
    runtime.validate()?;
    Ok(runtime.server)
}

/// Requires `multiplexer` to report its own name followed by a version, and returns that report.
pub(crate) fn require_multiplexer(multiplexer: TerminalMultiplexer) -> Result<String, Error> {
    let (program, version_flag) = (
        multiplexer_program(multiplexer),
        multiplexer_version_flag(multiplexer),
    );
    let output = command_output(Path::new(program), &[version_flag])?;
    let version = output.stdout.trim();
    if !output.status.success() || !version.starts_with(&format!("{program} ")) {
        return Err(Error::Unavailable(format!(
            "`{program} {version_flag}` did not report a usable {program} installation: {}",
            output.diagnostic()
        )));
    }
    Ok(version.to_owned())
}

fn command_output(program: &Path, arguments: &[&str]) -> Result<CommandOutput, Error> {
    bounded_output(
        &CommandRunner::new(VERSION_PROBE_DURATION_MAX),
        program,
        arguments,
    )
}

fn bounded_output(
    runner: &CommandRunner,
    program: &Path,
    arguments: &[&str],
) -> Result<CommandOutput, Error> {
    let arguments: Vec<String> = arguments
        .iter()
        .map(|&argument| argument.to_owned())
        .collect();
    runner
        .run(program, &arguments, &[])
        .map_err(|error| match error {
            process::Error::Spawn { source, .. } if source.kind() == io::ErrorKind::NotFound => {
                Error::Unavailable(format!(
                    "`{}` is not installed or executable",
                    program.display()
                ))
            }
            process::Error::Timeout { .. } => Error::Unavailable(error.to_string()),
            error => Error::Unexpected(format!("running `{}` failed: {error}", program.display())),
        })
}

#[cfg(all(test, unix))]
mod tests {
    use std::time::Instant;

    use super::*;

    #[test]
    fn a_saved_lifecycle_selects_its_multiplexer() {
        assert_eq!(
            lifecycle_multiplexer("tmux"),
            Some(TerminalMultiplexer::Tmux)
        );
        assert_eq!(
            lifecycle_multiplexer("herdr-core"),
            Some(TerminalMultiplexer::HerdrCore)
        );
        for saved in ["shell", "screen"] {
            assert_eq!(lifecycle_multiplexer(saved), None, "{saved}");
        }
    }

    #[test]
    fn a_version_probe_that_does_not_answer_fails_within_its_budget() {
        let started = Instant::now();

        let error = bounded_output(
            &CommandRunner::new(Duration::from_millis(100)),
            Path::new("sh"),
            &["-c", "sleep 5"],
        )
        .err()
        .unwrap();

        assert!(matches!(error, Error::Unavailable(_)), "{error:?}");
        assert!(started.elapsed() < Duration::from_secs(2));
    }
}
