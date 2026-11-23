//! Runtime multiplexer selection and process adapter composition.

use std::{ffi::OsString, path::PathBuf, sync::Arc};

use mimux_application::ports::TerminalClient;
use mimux_infra::{
    herdr_core::HerdrCore,
    multiplexer::{Multiplexer, MultiplexerAdapter},
    tmux::Tmux,
};
use mimux_local_transport::instance::{self, InstanceSelectionError};
use mimux_models::{
    TerminalMultiplexer, TerminalShellLifecycle, connections::ConfiguredServerPort,
    terminal::TerminalInstancePort,
};

use crate::cli::MultiplexerKind;

mod local_panes;

pub(crate) use local_panes::{LocalPanes, PaneServer};

/// Selects the process-wide terminal lifecycle from the persisted setting and CLI override.
///
/// # Examples
///
/// ```
/// use mimux_models::{TerminalMultiplexer, TerminalShellLifecycle};
/// use mimux_server::{cli::MultiplexerKind, mux::resolve_terminal_shell_lifecycle};
///
/// assert_eq!(
///     resolve_terminal_shell_lifecycle(None, TerminalShellLifecycle::Shell),
///     TerminalShellLifecycle::Shell
/// );
/// assert_eq!(
///     resolve_terminal_shell_lifecycle(
///         Some(MultiplexerKind::Tmux),
///         TerminalShellLifecycle::Shell,
///     ),
///     TerminalShellLifecycle::Multiplexer(TerminalMultiplexer::Tmux)
/// );
/// ```
#[must_use]
pub fn resolve_terminal_shell_lifecycle(
    explicit: Option<MultiplexerKind>,
    configured: TerminalShellLifecycle,
) -> TerminalShellLifecycle {
    match explicit {
        Some(kind) => TerminalShellLifecycle::Multiplexer(TerminalMultiplexer::from(kind)),
        None => configured,
    }
}

/// Names the environment variable that selects the tmux executable.
pub const TMUX_BINARY_ENVIRONMENT: &str = "MIMUX_TMUX_BINARY";

/// Names the environment variable that selects herdr-core's `hc` executable.
pub const HC_BINARY_ENVIRONMENT: &str = "MIMUX_HC_BINARY";

/// The multiplexer executables this process drives, each from its override variable or else
/// found on `PATH`.
///
/// A wrapper found on `PATH`, such as a version-manager shim, adds its startup cost to every
/// command, and tmux activity scans run them continuously.
#[derive(Clone, Debug)]
pub struct MultiplexerExecutables {
    pub tmux: Tmux,
    pub herdr_core: HerdrCore,
}

impl MultiplexerExecutables {
    /// Drives multiplexers whose new sessions reach the server instance `instance_port` names.
    #[must_use]
    pub fn with_instance_port(self, instance_port: TerminalInstancePort) -> Self {
        Self {
            tmux: self.tmux.with_instance_port(instance_port),
            herdr_core: self.herdr_core.with_instance_port(instance_port),
        }
    }

    /// Reads [`TMUX_BINARY_ENVIRONMENT`] and [`HC_BINARY_ENVIRONMENT`] from this process.
    ///
    /// # Errors
    ///
    /// Returns an error when a set variable is empty or not UTF-8.
    pub fn from_environment() -> anyhow::Result<Self> {
        Self::from_overrides(
            std::env::var_os(TMUX_BINARY_ENVIRONMENT),
            std::env::var_os(HC_BINARY_ENVIRONMENT),
        )
    }

    /// Selects each executable from its override, defaulting to the program name on `PATH`.
    ///
    /// # Examples
    ///
    /// ```
    /// use mimux_infra::multiplexer::Multiplexer as _;
    /// use mimux_models::TerminalMultiplexer;
    /// use mimux_server::mux::{MultiplexerExecutables, compose_driver};
    ///
    /// let executables =
    ///     MultiplexerExecutables::from_overrides(Some("/opt/tmux/bin/tmux".into()), None).unwrap();
    /// let tmux = compose_driver(TerminalMultiplexer::Tmux, &executables, "/home/user".into());
    /// assert_eq!(tmux.executable(), "/opt/tmux/bin/tmux");
    /// let hc = compose_driver(
    ///     TerminalMultiplexer::HerdrCore,
    ///     &executables,
    ///     "/home/user".into(),
    /// );
    /// assert_eq!(hc.executable(), "hc");
    /// ```
    ///
    /// # Errors
    ///
    /// Returns an error when an override is empty or not UTF-8.
    pub fn from_overrides(tmux: Option<OsString>, hc: Option<OsString>) -> anyhow::Result<Self> {
        Ok(Self {
            tmux: configured_executable(TMUX_BINARY_ENVIRONMENT, tmux)?
                .map_or_else(Tmux::default, Tmux::at),
            herdr_core: configured_executable(HC_BINARY_ENVIRONMENT, hc)?
                .map_or_else(HerdrCore::default, HerdrCore::at),
        })
    }
}

fn configured_executable(
    variable: &str,
    configured: Option<OsString>,
) -> anyhow::Result<Option<String>> {
    let Some(configured) = configured else {
        return Ok(None);
    };
    let executable = configured
        .into_string()
        .map_err(|_| anyhow::anyhow!("{variable} must be a UTF-8 path"))?;
    anyhow::ensure!(!executable.is_empty(), "{variable} must name an executable");
    Ok(Some(executable))
}

/// Composes the application terminal port for serve mode, whose new terminals reach the server
/// instance `instance_port` names.
///
/// # Examples
///
/// ```
/// use mimux_models::terminal::TerminalInstancePort;
/// use mimux_server::mux::{MultiplexerExecutables, compose_terminal};
///
/// let executables = MultiplexerExecutables::from_overrides(None, None).unwrap();
/// let terminal = compose_terminal(
///     None,
///     &executables,
///     "/home/user".into(),
///     TerminalInstancePort::default(),
/// );
/// assert_eq!(std::sync::Arc::strong_count(&terminal), 1);
/// ```
#[must_use]
pub fn compose_terminal(
    lifecycle: Option<TerminalShellLifecycle>,
    executables: &MultiplexerExecutables,
    home: PathBuf,
    instance_port: TerminalInstancePort,
) -> Arc<dyn TerminalClient> {
    match lifecycle {
        Some(TerminalShellLifecycle::Multiplexer(multiplexer)) => compose_driver(
            multiplexer,
            &executables.clone().with_instance_port(instance_port),
            home,
        ),
        Some(TerminalShellLifecycle::Shell) => Arc::new(
            mimux_infra::shell::LocalShellTerminalClient::default()
                .with_instance_port(instance_port),
        ),
        None => Arc::new(mimux_infra::hermetic::NullTerminalClient),
    }
}

/// The `MIMUX_PORT` the terminals of the server listening on `bound_port` take: none when the
/// clients in them reach that port without it, through `server.port` in the configuration this
/// process reads or else the default port.
///
/// An unreadable configuration names no port, so the terminals take the server's.
#[must_use]
pub fn terminal_instance_port(bound_port: u16) -> TerminalInstancePort {
    let Ok(server_port) = ConfiguredServerPort::try_new(bound_port) else {
        return TerminalInstancePort::default();
    };
    let client_default_port = configured_client_default_port()
        .inspect_err(|error| {
            tracing::warn!(
                %error,
                "new terminals reach this server through MIMUX_PORT: the clients' default port is unknown"
            );
        })
        .ok();
    TerminalInstancePort::new(server_port, client_default_port)
}

/// The port a client resolves without `--port` or `MIMUX_PORT`.
fn configured_client_default_port() -> Result<ConfiguredServerPort, InstanceSelectionError> {
    let path = instance::configuration_path()?;
    Ok(
        instance::configured_port(&instance::read_configuration(&path)?, &path)?
            .unwrap_or(ConfiguredServerPort::DEFAULT),
    )
}

/// Composes the selected interactive and operational multiplexer adapter.
#[must_use]
pub fn compose_driver(
    multiplexer: TerminalMultiplexer,
    executables: &MultiplexerExecutables,
    home: PathBuf,
) -> Arc<dyn Multiplexer> {
    match multiplexer {
        TerminalMultiplexer::Tmux => {
            Arc::new(MultiplexerAdapter::new(executables.tmux.clone(), home))
        }
        TerminalMultiplexer::HerdrCore => Arc::new(MultiplexerAdapter::new(
            executables.herdr_core.clone(),
            home,
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn executables_default_to_the_path_and_reject_empty_overrides() {
        let executables = MultiplexerExecutables::from_overrides(None, None).unwrap();
        for (multiplexer, expected) in [
            (TerminalMultiplexer::Tmux, "tmux"),
            (TerminalMultiplexer::HerdrCore, "hc"),
        ] {
            assert_eq!(
                compose_driver(multiplexer, &executables, "/home/user".into()).executable(),
                expected
            );
        }
        let hc = MultiplexerExecutables::from_overrides(None, Some("/opt/hc".into())).unwrap();
        assert_eq!(
            compose_driver(TerminalMultiplexer::HerdrCore, &hc, "/home/user".into()).label(),
            "herdr-core"
        );
        assert!(MultiplexerExecutables::from_overrides(Some(OsString::new()), None).is_err());
        assert!(MultiplexerExecutables::from_overrides(None, Some(OsString::new())).is_err());
    }

    #[test]
    fn cli_override_takes_precedence_over_the_persisted_lifecycle() {
        assert_eq!(
            resolve_terminal_shell_lifecycle(
                Some(crate::cli::MultiplexerKind::HerdrCore),
                TerminalShellLifecycle::Multiplexer(TerminalMultiplexer::Tmux),
            ),
            TerminalShellLifecycle::Multiplexer(TerminalMultiplexer::HerdrCore)
        );
        assert_eq!(
            resolve_terminal_shell_lifecycle(None, TerminalShellLifecycle::Shell),
            TerminalShellLifecycle::Shell
        );
    }
}
