use std::{
    fs,
    io::{self, Write as _},
    path::{Path, PathBuf},
    process::{Command, Output},
    thread,
    time::{Duration, Instant},
};

use directories::BaseDirs;

use crate::{
    Error, ServiceStatus,
    launchd::{LABEL, LaunchAgent, reports_running},
};

const STOP_WAIT_MAX: Duration = Duration::from_secs(5);
const STOP_WAIT_RETRY: Duration = Duration::from_millis(50);

/// The installed Mimux LaunchAgent and the arguments needed to register it.
#[derive(Clone, Debug)]
pub struct MimuxService {
    server: PathBuf,
    port: u16,
}

impl MimuxService {
    #[must_use]
    pub fn new(server: impl Into<PathBuf>, port: u16) -> Self {
        Self {
            server: server.into(),
            port,
        }
    }

    /// Reports whether the LaunchAgent is registered and running.
    pub fn status() -> Result<ServiceStatus, Error> {
        service_status(&registration_path()?)
    }

    /// Writes and bootstraps the LaunchAgent without leaving it running.
    pub fn register(&self, autostart_enabled: bool) -> Result<(), Error> {
        let paths = ServicePaths::resolve()?;
        fs::create_dir_all(&paths.logs).map_err(|source| Error::Native {
            action: "creating the Mimux log directory",
            source,
        })?;
        fs::create_dir_all(paths.registration.parent().ok_or_else(|| Error::Platform {
            action: "resolving the LaunchAgents directory",
            diagnostic: "the registration path has no parent".to_owned(),
        })?)
        .map_err(|source| Error::Native {
            action: "creating the LaunchAgents directory",
            source,
        })?;
        if launchctl_print()?.status.success() {
            bootout()?;
        }
        write_registration(
            &paths.registration,
            &LaunchAgent {
                server: &self.server,
                port: self.port,
                standard_out: &paths.standard_out,
                standard_error: &paths.standard_error,
            }
            .render(autostart_enabled),
        )?;
        run_launchctl(
            "bootstrapping the Mimux LaunchAgent",
            &["bootstrap", &domain(), path_text(&paths.registration)?],
        )?;
        if Self::status()? == ServiceStatus::Running {
            Self::stop()?;
        }
        Ok(())
    }

    /// Boots out the LaunchAgent and removes its registration.
    pub fn unregister() -> Result<(), Error> {
        let path = registration_path()?;
        if launchctl_print()?.status.success() {
            bootout()?;
        }
        match fs::remove_file(path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(source) => Err(Error::Native {
                action: "removing the Mimux LaunchAgent registration",
                source,
            }),
        }
    }

    /// Starts the registered LaunchAgent on demand.
    pub fn start() -> Result<(), Error> {
        let path = registration_path()?;
        if !path.try_exists().map_err(|source| Error::Native {
            action: "checking the Mimux LaunchAgent registration",
            source,
        })? {
            return Err(Error::NotInstalled);
        }
        if !launchctl_print()?.status.success() {
            run_launchctl(
                "bootstrapping the Mimux LaunchAgent",
                &["bootstrap", &domain(), path_text(&path)?],
            )?;
        }
        run_launchctl(
            "starting the Mimux LaunchAgent",
            &["kickstart", "-k", &service_target()],
        )
    }

    /// Stops the running LaunchAgent without unregistering it.
    pub fn stop() -> Result<(), Error> {
        if Self::status()? != ServiceStatus::Running {
            return Ok(());
        }
        run_launchctl(
            "stopping the Mimux LaunchAgent",
            &["kill", "SIGTERM", &service_target()],
        )?;
        let deadline = Instant::now() + STOP_WAIT_MAX;
        while Self::status()? == ServiceStatus::Running {
            if Instant::now() >= deadline {
                return Err(Error::Platform {
                    action: "stopping the Mimux LaunchAgent",
                    diagnostic: format!("the job was still running after {STOP_WAIT_MAX:?}"),
                });
            }
            thread::sleep(STOP_WAIT_RETRY);
        }
        Ok(())
    }

    /// Updates the next-login behavior without disturbing the running job.
    pub fn set_autostart(&self, enabled: bool) -> Result<(), Error> {
        if Self::status()? == ServiceStatus::NotInstalled {
            return Err(Error::NotInstalled);
        }
        let paths = ServicePaths::resolve()?;
        write_registration(
            &paths.registration,
            &LaunchAgent {
                server: &self.server,
                port: self.port,
                standard_out: &paths.standard_out,
                standard_error: &paths.standard_error,
            }
            .render(enabled),
        )
    }
}

struct ServicePaths {
    registration: PathBuf,
    logs: PathBuf,
    standard_out: PathBuf,
    standard_error: PathBuf,
}

impl ServicePaths {
    fn resolve() -> Result<Self, Error> {
        let home = BaseDirs::new()
            .map(|directories| directories.home_dir().to_path_buf())
            .ok_or_else(|| Error::Platform {
                action: "resolving the macOS user directories",
                diagnostic: "the current user has no home directory".to_owned(),
            })?;
        let logs = home.join("Library/Logs/Mimux");
        Ok(Self {
            registration: home
                .join("Library/LaunchAgents")
                .join(format!("{LABEL}.plist")),
            standard_out: logs.join("mimux-server.log"),
            standard_error: logs.join("mimux-server.error.log"),
            logs,
        })
    }
}

fn service_status(registration: &Path) -> Result<ServiceStatus, Error> {
    let output = launchctl_print()?;
    if output.status.success() {
        return Ok(
            if reports_running(&String::from_utf8_lossy(&output.stdout)) {
                ServiceStatus::Running
            } else {
                ServiceStatus::Stopped
            },
        );
    }
    registration
        .try_exists()
        .map(|exists| {
            if exists {
                ServiceStatus::Stopped
            } else {
                ServiceStatus::NotInstalled
            }
        })
        .map_err(|source| Error::Native {
            action: "checking the Mimux LaunchAgent registration",
            source,
        })
}

fn write_registration(path: &Path, contents: &str) -> Result<(), Error> {
    let parent = path.parent().ok_or_else(|| Error::Platform {
        action: "writing the Mimux LaunchAgent registration",
        diagnostic: "the registration path has no parent".to_owned(),
    })?;
    let mut temporary =
        tempfile::NamedTempFile::new_in(parent).map_err(|source| Error::Native {
            action: "creating the Mimux LaunchAgent registration",
            source,
        })?;
    temporary
        .write_all(contents.as_bytes())
        .and_then(|()| temporary.as_file().sync_all())
        .map_err(|source| Error::Native {
            action: "writing the Mimux LaunchAgent registration",
            source,
        })?;
    temporary.persist(path).map_err(|error| Error::Native {
        action: "publishing the Mimux LaunchAgent registration",
        source: error.error,
    })?;
    Ok(())
}

fn registration_path() -> Result<PathBuf, Error> {
    ServicePaths::resolve().map(|paths| paths.registration)
}

fn bootout() -> Result<(), Error> {
    run_launchctl(
        "booting out the Mimux LaunchAgent",
        &["bootout", &service_target()],
    )
}

fn launchctl_print() -> Result<Output, Error> {
    Command::new("launchctl")
        .args(["print", &service_target()])
        .output()
        .map_err(|source| Error::Native {
            action: "reading the Mimux LaunchAgent status",
            source,
        })
}

fn run_launchctl(action: &'static str, arguments: &[&str]) -> Result<(), Error> {
    let output = Command::new("launchctl")
        .args(arguments)
        .output()
        .map_err(|source| Error::Native { action, source })?;
    if output.status.success() {
        return Ok(());
    }
    Err(Error::Platform {
        action,
        diagnostic: diagnostic(&output),
    })
}

fn domain() -> String {
    format!("gui/{}", unsafe { libc::getuid() })
}

fn service_target() -> String {
    format!("{}/{LABEL}", domain())
}

fn path_text(path: &Path) -> Result<&str, Error> {
    path.to_str().ok_or_else(|| Error::Platform {
        action: "passing a path to launchctl",
        diagnostic: format!("path is not valid UTF-8: {}", path.display()),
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
