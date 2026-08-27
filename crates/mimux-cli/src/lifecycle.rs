use std::{
    ffi::OsString,
    io,
    path::{Path, PathBuf},
    process::{Command, Output},
};

use service_manager::{
    RestartPolicy, ServiceInstallCtx, ServiceLabel, ServiceLevel, ServiceManager, ServiceStartCtx,
    ServiceStatus, ServiceStatusCtx, ServiceStopCtx, ServiceUninstallCtx,
};

use crate::{config::UserConfig, error::Error, output::Outcome};

const SERVER_BINARY: &str = "mimux-server";
const MIGRATOR_BINARY: &str = "mimux-migrator";

pub fn setup(port: u16, configuration: &mut UserConfig) -> Result<Outcome, Error> {
    require_linux()?;
    let runtime = Runtime::locate()?;
    runtime.validate()?;
    require_tmux()?;

    let manager = user_service_manager()?;
    let status = service_status(manager.as_ref())?;
    if status == ServiceStatus::Running {
        stop_service(manager.as_ref())?;
    }

    run_migrator(&runtime.migrator)?;
    configuration.save_server_port(port)?;
    if status != ServiceStatus::NotInstalled {
        uninstall_service(manager.as_ref())?;
    }
    install_service(manager.as_ref(), &runtime.server, port, false)?;
    reload_systemd_user_manager()?;

    Ok(Outcome::success(format!(
        "Mimux setup complete.\nConfiguration: {}\nService: registered and stopped\nAutostart: disabled\nNext: mimux up",
        configuration.path().display()
    )))
}

pub fn up() -> Result<Outcome, Error> {
    require_linux()?;
    let manager = user_service_manager()?;
    match service_status(manager.as_ref())? {
        ServiceStatus::NotInstalled => Err(Error::Unavailable(
            "the Mimux user service is not registered; run `mimux setup` first".to_owned(),
        )),
        ServiceStatus::Running => Ok(Outcome::success("Mimux service is already running")),
        ServiceStatus::Stopped(_) => {
            manager
                .start(ServiceStartCtx {
                    label: service_label(),
                })
                .map_err(|error| service_error("starting the Mimux user service", &error))?;
            Ok(Outcome::success("Mimux service started"))
        }
    }
}

pub fn down() -> Result<Outcome, Error> {
    require_linux()?;
    let manager = user_service_manager()?;
    match service_status(manager.as_ref())? {
        ServiceStatus::NotInstalled => Ok(Outcome::success(
            "Mimux service is not registered; nothing to stop",
        )),
        ServiceStatus::Stopped(_) => Ok(Outcome::success("Mimux service is already stopped")),
        ServiceStatus::Running => {
            stop_service(manager.as_ref())?;
            Ok(Outcome::success("Mimux service stopped"))
        }
    }
}

pub fn set_autostart(port: u16, enabled: bool) -> Result<Outcome, Error> {
    require_linux()?;
    let runtime = Runtime::locate()?;
    require_binary_version(&runtime.server, SERVER_BINARY)?;
    let manager = user_service_manager()?;
    if service_status(manager.as_ref())? == ServiceStatus::NotInstalled {
        return Err(Error::Unavailable(
            "the Mimux user service is not registered; run `mimux setup` first".to_owned(),
        ));
    }

    uninstall_service(manager.as_ref())?;
    install_service(manager.as_ref(), &runtime.server, port, enabled)?;
    reload_systemd_user_manager()?;
    let state = if enabled { "enabled" } else { "disabled" };
    Ok(Outcome::success(format!("Mimux autostart {state}")))
}

struct Runtime {
    server: PathBuf,
    migrator: PathBuf,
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
            server: directory.join(SERVER_BINARY),
            migrator: directory.join(MIGRATOR_BINARY),
        })
    }

    fn validate(&self) -> Result<(), Error> {
        require_binary_version(&self.server, SERVER_BINARY)?;
        require_binary_version(&self.migrator, MIGRATOR_BINARY)
    }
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

fn require_tmux() -> Result<(), Error> {
    let output = command_output(Path::new("tmux"), &["-V"])?;
    let version = String::from_utf8_lossy(&output.stdout);
    if !output.status.success() || !version.trim().starts_with("tmux ") {
        return Err(Error::Unavailable(format!(
            "`tmux -V` did not report a usable tmux installation: {}",
            diagnostic(&output)
        )));
    }
    Ok(())
}

fn run_migrator(path: &Path) -> Result<(), Error> {
    let output = command_output(path, &[])?;
    if output.status.success() {
        return Ok(());
    }
    Err(Error::Unexpected(format!(
        "database migration failed: {}",
        diagnostic(&output)
    )))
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

fn user_service_manager() -> Result<Box<dyn ServiceManager>, Error> {
    let mut manager = <dyn ServiceManager>::native()
        .map_err(|error| service_error("selecting the native service manager", &error))?;
    manager
        .set_level(ServiceLevel::User)
        .map_err(|error| service_error("selecting user-service scope", &error))?;
    Ok(manager)
}

fn service_status(manager: &dyn ServiceManager) -> Result<ServiceStatus, Error> {
    manager
        .status(ServiceStatusCtx {
            label: service_label(),
        })
        .map_err(|error| service_error("reading the Mimux user-service status", &error))
}

fn install_service(
    manager: &dyn ServiceManager,
    server: &Path,
    port: u16,
    autostart: bool,
) -> Result<(), Error> {
    manager
        .install(ServiceInstallCtx {
            label: service_label(),
            program: server.to_path_buf(),
            args: vec![OsString::from("--port"), OsString::from(port.to_string())],
            contents: None,
            username: None,
            working_directory: None,
            environment: None,
            autostart,
            restart_policy: RestartPolicy::Never,
        })
        .map_err(|error| service_error("registering the Mimux user service", &error))
}

fn uninstall_service(manager: &dyn ServiceManager) -> Result<(), Error> {
    manager
        .uninstall(ServiceUninstallCtx {
            label: service_label(),
        })
        .map_err(|error| service_error("replacing the Mimux user service", &error))
}

fn stop_service(manager: &dyn ServiceManager) -> Result<(), Error> {
    manager
        .stop(ServiceStopCtx {
            label: service_label(),
        })
        .map_err(|error| service_error("stopping the Mimux user service", &error))
}

fn service_label() -> ServiceLabel {
    ServiceLabel {
        qualifier: None,
        organization: None,
        application: "mimux".to_owned(),
    }
}

fn service_error(action: &str, error: &io::Error) -> Error {
    Error::Unavailable(format!("{action} failed: {error}"))
}

#[cfg(target_os = "linux")]
#[allow(
    clippy::unnecessary_wraps,
    reason = "the shared call site must also return the unsupported-platform error"
)]
fn require_linux() -> Result<(), Error> {
    Ok(())
}

#[cfg(not(target_os = "linux"))]
fn require_linux() -> Result<(), Error> {
    Err(Error::Unavailable(
        "service setup is currently supported on Linux only".to_owned(),
    ))
}

fn reload_systemd_user_manager() -> Result<(), Error> {
    match Command::new("systemctl")
        .args(["--user", "daemon-reload"])
        .output()
    {
        Ok(output) if output.status.success() => Ok(()),
        Ok(output) => Err(Error::Unavailable(format!(
            "reloading the user service manager failed: {}",
            diagnostic(&output)
        ))),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(Error::Unexpected(format!(
            "reloading the user service manager failed: {error}"
        ))),
    }
}
