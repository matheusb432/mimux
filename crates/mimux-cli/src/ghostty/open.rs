use std::{
    ffi::OsString,
    path::Path,
    process::{ExitStatus, Stdio},
    time::Duration,
};

use mimux_infra::ghostty::{controller, settings::companion_log_path};
use mimux_models::connections::ConfiguredServerPort;
use mimux_wire::ghostty::Action;
use tokio::io::AsyncReadExt as _;

use crate::{
    error::Error,
    output::{ExitCode, Outcome},
};

const STARTUP_DURATION_MAX: Duration = Duration::from_secs(60);
const STARTUP_POLL_INTERVAL: Duration = Duration::from_millis(100);
const STARTUP_REPORT_BYTES_MAX: u64 = 16 * 1024;
const STARTUP_REPORT_READ_DURATION_MAX: Duration = Duration::from_secs(2);

enum Startup {
    Confirmed,
    Exited(ExitStatus),
}

enum CompanionOutput {
    Inherit,
    Capture,
}

/// Starts the companion in the background and returns once it answers on the session bus.
pub(super) async fn run(
    port: ConfiguredServerPort,
    profile: Option<String>,
    binary: &Path,
    config: &Path,
) -> Result<Outcome, Error> {
    let (startup, _companion) =
        start(port, profile, binary, config, CompanionOutput::Inherit).await?;
    match startup {
        Startup::Confirmed => Ok(Outcome::success("Ghostty desktop opened.")),
        // The companion reported its own outcome on the inherited output.
        Startup::Exited(status) => match status.code() {
            Some(code) => Ok(Outcome {
                code: ExitCode::from_value(code),
                stdout: String::new(),
                stderr: String::new(),
            }),
            None => Err(Error::Unexpected(format!(
                "the Ghostty desktop ended during startup ({status})"
            ))),
        },
    }
}

/// Starts the desktop for the picker, returning the companion's failure report instead of letting
/// it write over the picker's screen.
pub(super) async fn start_for_picker(
    port: ConfiguredServerPort,
    binary: &Path,
    config: &Path,
) -> Result<(), Error> {
    let (startup, mut companion) =
        start(port, None, binary, config, CompanionOutput::Capture).await?;
    match startup {
        Startup::Exited(status) if !status.success() => {
            let report = read_startup_report(companion.stderr.take()).await;
            let report = report.trim();
            Err(Error::Unavailable(if report.is_empty() {
                format!("the Ghostty desktop ended during startup ({status})")
            } else {
                report.strip_prefix("mimux: ").unwrap_or(report).to_owned()
            }))
        }
        Startup::Confirmed | Startup::Exited(_) => Ok(()),
    }
}

async fn start(
    port: ConfiguredServerPort,
    profile: Option<String>,
    binary: &Path,
    config: &Path,
    output: CompanionOutput,
) -> Result<(Startup, tokio::process::Child), Error> {
    let log = companion_log_path(config, port.get())
        .map_err(|error| Error::Unavailable(format!("{error:#}")))?;
    let executable = std::env::current_exe().map_err(|error| {
        Error::Unexpected(format!("locating the mimux executable failed: {error}"))
    })?;
    let mut binary_argument = OsString::from("--binary=");
    binary_argument.push(binary);
    let mut command = tokio::process::Command::new(executable);
    command
        .arg(format!("--port={port}"))
        .args(["ghostty", "companion"])
        .arg(binary_argument)
        .args(profile.map(|profile| format!("--profile={profile}")))
        .stdin(Stdio::null());
    if let CompanionOutput::Capture = output {
        command.stdout(Stdio::null()).stderr(Stdio::piped());
    }
    let mut companion = command.spawn().map_err(|error| {
        Error::Unexpected(format!("starting the Ghostty desktop failed: {error}"))
    })?;
    let companion_pid = companion.id().ok_or_else(|| {
        Error::Unexpected("the Ghostty desktop exited before it was tracked".to_owned())
    })?;
    let startup = tokio::time::timeout(
        STARTUP_DURATION_MAX,
        wait_for_startup(port.get(), &mut companion, companion_pid),
    )
    .await;
    match startup {
        Ok(Ok(startup)) => Ok((startup, companion)),
        Ok(Err(error)) => Err(Error::Unexpected(format!(
            "waiting for the Ghostty desktop failed: {error}"
        ))),
        Err(_) => Err(Error::Unavailable(format!(
            "the Ghostty desktop did not confirm startup within {} seconds; inspect `{}` or run `mimux ghostty stop`",
            STARTUP_DURATION_MAX.as_secs(),
            log.display(),
        ))),
    }
}

async fn read_startup_report(stderr: Option<tokio::process::ChildStderr>) -> String {
    let mut report = Vec::new();
    if let Some(stderr) = stderr {
        let mut stderr = stderr.take(STARTUP_REPORT_BYTES_MAX);
        let read = stderr.read_to_end(&mut report);
        let _ = tokio::time::timeout(STARTUP_REPORT_READ_DURATION_MAX, read).await;
    }
    String::from_utf8_lossy(&report).into_owned()
}

async fn wait_for_startup(
    port: u16,
    companion: &mut tokio::process::Child,
    companion_pid: u32,
) -> std::io::Result<Startup> {
    let bus = zbus::Connection::session().await.ok();
    loop {
        if let Some(status) = companion.try_wait()? {
            return Ok(Startup::Exited(status));
        }
        if let Some(bus) = &bus
            && answers(bus, port, companion_pid).await
        {
            return Ok(Startup::Confirmed);
        }
        tokio::time::sleep(STARTUP_POLL_INTERVAL).await;
    }
}

/// Confirms this companion only: it claims the desktop name before launching the renderer and
/// answers requests once running, while an earlier desktop may own the name instead.
async fn answers(bus: &zbus::Connection, port: u16, companion_pid: u32) -> bool {
    let owner_pid = async {
        let name = zbus::names::BusName::try_from(controller::name(port))?;
        Ok::<_, zbus::Error>(
            zbus::fdo::DBusProxy::new(bus)
                .await?
                .get_connection_unix_process_id(name)
                .await?,
        )
    };
    owner_pid.await.is_ok_and(|pid| pid == companion_pid)
        && controller::send(port, Action::State).await.is_ok()
}
