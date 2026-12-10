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

use crate::{Error, ServiceStatus, command_diagnostic};

/// The installed Mimux user service and the arguments needed to register it.
#[derive(Clone, Debug)]
pub struct MimuxService {
    server: PathBuf,
    port: u16,
}

impl MimuxService {
    /// What registers the service, as a report names it.
    pub const REGISTRATION: &str = "systemd user unit `mimux.service`";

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

    /// Removes the registered service without changing its running process, and has the native
    /// user-service manager forget the unit, which it keeps loaded after a failed unit's file is
    /// gone, as an earlier removal can leave it.
    pub fn unregister() -> Result<(), Error> {
        let manager = user_service_manager()?;
        let unit = unit_path()?;
        if unit.try_exists().map_err(|source| Error::Native {
            action: "checking the Mimux user unit",
            source,
        })? {
            uninstall_service(manager.as_ref())?;
        }
        reload_native_user_manager()?;
        if service_status(manager.as_ref())? == ServiceStatus::NotInstalled {
            return Ok(());
        }
        reset_failed_unit()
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
    let mut manager = <dyn ServiceManager>::native()
        .map_err(|source| selection_error("selecting the native service manager", source))?;
    manager
        .set_level(ServiceLevel::User)
        .map_err(|source| selection_error("selecting user-service scope", source))?;
    Ok(manager)
}

/// `source` as this machine having no manager for user services when it says so, as
/// `service-manager` does without `systemctl` on PATH and for `OpenRC`, which runs none.
fn selection_error(action: &'static str, source: io::Error) -> Error {
    if source.kind() == io::ErrorKind::Unsupported {
        Error::NoServiceManager { source }
    } else {
        Error::Native { action, source }
    }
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
        .map_err(
            |source| match unreachable_user_manager(&source.to_string()) {
                Some(diagnostic) => Error::UserManagerUnreachable { diagnostic },
                None => Error::Native {
                    action: "reading the Mimux user-service status",
                    source,
                },
            },
        )
}

/// What `systemctl` said when it could not connect to the user's manager, read from the message
/// `service-manager` makes of a failed command, `Command failed with exit code N: <stderr>`.
fn unreachable_user_manager(message: &str) -> Option<String> {
    let diagnostic = message
        .strip_prefix("Command failed with exit code ")
        .and_then(|rest| rest.split_once(": "))
        .map_or(message, |(_, stderr)| stderr)
        .trim();
    diagnostic
        .lines()
        .any(|line| line.starts_with("Failed to connect to") && line.contains("bus"))
        .then(|| diagnostic.to_owned())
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
/// A crash restarts the server, since gtl's clients reach its git module through it too.
fn unit_contents(server: &Path, port: u16, autostart_enabled: bool) -> String {
    let install = if autostart_enabled {
        "\n[Install]\nWantedBy=default.target"
    } else {
        ""
    };
    format!(
        "[Unit]\nDescription={}\n[Service]\nExecStart={} --port {port}\nKillMode=mixed\nRestart=on-failure\nRestartSec=2s{install}",
        service_label().to_script_name(),
        exec_word(&server.to_string_lossy()),
    )
}

/// `word` as one `ExecStart` argument: double-quoted, since systemd splits unquoted words at
/// whitespace, with its `%` specifiers and `$` variables escaped so a path holding them stays
/// literal.
fn exec_word(word: &str) -> String {
    let mut quoted = String::with_capacity(word.len() + 2);
    quoted.push('"');
    for character in word.chars() {
        match character {
            '"' | '\\' => {
                quoted.push('\\');
                quoted.push(character);
            }
            '%' => quoted.push_str("%%"),
            '$' => quoted.push_str("$$"),
            _ => quoted.push(character),
        }
    }
    quoted.push('"');
    quoted
}

fn uninstall_service(manager: &dyn ServiceManager) -> Result<(), Error> {
    manager
        .uninstall(ServiceUninstallCtx {
            label: service_label(),
        })
        .map_err(|source| Error::Native {
            action: "removing the Mimux user service",
            source,
        })
}

/// The unit file `service-manager` writes and removes.
fn unit_path() -> Result<PathBuf, Error> {
    service_manager::systemd_user_dir_path()
        .map(|directory| directory.join(unit_name()))
        .map_err(|source| Error::Native {
            action: "locating the Mimux user unit",
            source,
        })
}

fn unit_name() -> String {
    format!("{}.service", service_label().to_script_name())
}

fn reset_failed_unit() -> Result<(), Error> {
    const ACTION: &str = "forgetting the removed Mimux user unit";
    let output = Command::new("systemctl")
        .args(["--user", "reset-failed", &unit_name()])
        .output()
        .map_err(|source| Error::Native {
            action: ACTION,
            source,
        })?;
    if output.status.success() {
        Ok(())
    } else {
        Err(Error::Platform {
            action: ACTION,
            diagnostic: command_diagnostic(&output),
        })
    }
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
            diagnostic: command_diagnostic(&output),
        }),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(source) => Err(Error::Native {
            action: "reloading the user service manager",
            source,
        }),
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::{exec_word, unit_contents, unreachable_user_manager};

    #[test]
    fn the_unit_restarts_a_crashed_server_and_stops_only_the_server() {
        let unit = unit_contents(Path::new("/bin/mimux-server"), 7681, true);

        assert!(unit.contains("ExecStart=\"/bin/mimux-server\" --port 7681\n"));
        assert!(unit.contains("\nKillMode=mixed\n"));
        assert!(unit.contains("\nRestart=on-failure\n"));
        assert!(unit.ends_with("[Install]\nWantedBy=default.target"));
    }

    #[test]
    fn a_status_systemctl_failed_to_read_for_want_of_the_user_bus_names_what_it_said() {
        for said in [
            "Failed to connect to bus: No medium found",
            "Failed to connect to user scope bus via local transport: $DBUS_SESSION_BUS_ADDRESS \
             and $XDG_RUNTIME_DIR not defined",
        ] {
            assert_eq!(
                unreachable_user_manager(&format!("Command failed with exit code 1: {said}\n")),
                Some(said.to_owned())
            );
        }
        assert_eq!(
            unreachable_user_manager("Command failed with exit code 1: Access denied\n"),
            None
        );
    }

    #[test]
    fn an_exec_word_keeps_spaces_specifiers_variables_and_quotes_literal() {
        assert_eq!(
            exec_word(r#"/home/a b/100%/$HOME/"q"\x"#),
            r#""/home/a b/100%%/$$HOME/\"q\"\\x""#
        );
    }
}
