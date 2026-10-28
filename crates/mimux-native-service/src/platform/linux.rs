use std::{
    ffi::OsString,
    io,
    path::{Path, PathBuf},
    process::Command,
};

use service_manager::{
    RestartPolicy, ServiceInstallCtx, ServiceLabel, ServiceLevel, ServiceManager, ServiceStartCtx,
    ServiceStatusCtx, ServiceStopCtx, ServiceUninstallCtx,
};

use crate::{Error, ServiceStatus};

/// The installed Mimux user service and the arguments needed to register it.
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

    /// Reports whether the native user service is installed and running.
    pub fn status() -> Result<ServiceStatus, Error> {
        let manager = user_service_manager()?;
        service_status(manager.as_ref())
    }

    /// Registers the service and reloads the native user-service manager.
    pub fn register(&self, autostart_enabled: bool) -> Result<(), Error> {
        let manager = user_service_manager()?;
        install_service(manager.as_ref(), &self.server, self.port, autostart_enabled)?;
        reload_native_user_manager()
    }

    /// Removes the registered service without changing its running process.
    pub fn unregister() -> Result<(), Error> {
        let manager = user_service_manager()?;
        uninstall_service(manager.as_ref())
    }

    /// Starts the registered service.
    pub fn start() -> Result<(), Error> {
        let manager = user_service_manager()?;
        manager
            .start(ServiceStartCtx {
                label: service_label(),
            })
            .map_err(|source| Error::Native {
                action: "starting the Mimux user service",
                source,
            })
    }

    /// Stops the registered service.
    pub fn stop() -> Result<(), Error> {
        let manager = user_service_manager()?;
        manager
            .stop(ServiceStopCtx {
                label: service_label(),
            })
            .map_err(|source| Error::Native {
                action: "stopping the Mimux user service",
                source,
            })
    }

    /// Replaces the registration with the requested login-start behavior.
    pub fn set_autostart(&self, enabled: bool) -> Result<(), Error> {
        let manager = user_service_manager()?;
        if service_status(manager.as_ref())? == ServiceStatus::NotInstalled {
            return Err(Error::NotInstalled);
        }
        uninstall_service(manager.as_ref())?;
        install_service(manager.as_ref(), &self.server, self.port, enabled)?;
        reload_native_user_manager()
    }
}

fn user_service_manager() -> Result<Box<dyn ServiceManager>, Error> {
    let mut manager = <dyn ServiceManager>::native().map_err(|source| Error::Native {
        action: "selecting the native service manager",
        source,
    })?;
    manager
        .set_level(ServiceLevel::User)
        .map_err(|source| Error::Native {
            action: "selecting user-service scope",
            source,
        })?;
    Ok(manager)
}

fn service_status(manager: &dyn ServiceManager) -> Result<ServiceStatus, Error> {
    manager
        .status(ServiceStatusCtx {
            label: service_label(),
        })
        .map(|status| match status {
            service_manager::ServiceStatus::NotInstalled => ServiceStatus::NotInstalled,
            service_manager::ServiceStatus::Running => ServiceStatus::Running,
            service_manager::ServiceStatus::Stopped(_) => ServiceStatus::Stopped,
        })
        .map_err(|source| Error::Native {
            action: "reading the Mimux user-service status",
            source,
        })
}

fn install_service(
    manager: &dyn ServiceManager,
    server: &Path,
    port: u16,
    autostart_enabled: bool,
) -> Result<(), Error> {
    manager
        .install(ServiceInstallCtx {
            label: service_label(),
            program: server.to_path_buf(),
            args: vec![OsString::from("--port"), OsString::from(port.to_string())],
            contents: Some(unit_contents(server, port, autostart_enabled)),
            username: None,
            working_directory: None,
            environment: None,
            autostart: autostart_enabled,
            restart_policy: RestartPolicy::Never,
        })
        .map_err(|source| Error::Native {
            action: "registering the Mimux user service",
            source,
        })
}

/// The unit `service-manager` would write, plus `KillMode=mixed`: stopping signals only the
/// server, which ends its terminal streams as lost before its attach clients exit, so clients
/// reattach once it returns instead of reading that their sessions ended. systemd then kills the
/// clients left in the unit's group; the multiplexer server runs in its own scope and stays.
fn unit_contents(server: &Path, port: u16, autostart_enabled: bool) -> String {
    let install = if autostart_enabled {
        "\n[Install]\nWantedBy=default.target"
    } else {
        ""
    };
    format!(
        "[Unit]\nDescription={}\n[Service]\nExecStart={} --port {port}\nKillMode=mixed{install}",
        service_label().to_script_name(),
        server.display(),
    )
}

fn uninstall_service(manager: &dyn ServiceManager) -> Result<(), Error> {
    manager
        .uninstall(ServiceUninstallCtx {
            label: service_label(),
        })
        .map_err(|source| Error::Native {
            action: "replacing the Mimux user service",
            source,
        })
}

fn service_label() -> ServiceLabel {
    ServiceLabel {
        qualifier: None,
        organization: None,
        application: "mimux".to_owned(),
    }
}

fn reload_native_user_manager() -> Result<(), Error> {
    match Command::new("systemctl")
        .args(["--user", "daemon-reload"])
        .output()
    {
        Ok(output) if output.status.success() => Ok(()),
        Ok(output) => Err(Error::ReloadFailed {
            diagnostic: diagnostic(&output),
        }),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(source) => Err(Error::Native {
            action: "reloading the user service manager",
            source,
        }),
    }
}

fn diagnostic(output: &std::process::Output) -> String {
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
