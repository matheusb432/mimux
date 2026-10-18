//! Runtime multiplexer selection and process adapter composition.

use std::{ffi::OsString, path::PathBuf, sync::Arc};

use mimux_application::ports::TerminalClient;
use mimux_infra::{
    multiplexer::{Multiplexer, MultiplexerAdapter},
    tmux::Tmux,
    zellij::Zellij,
};
use mimux_models::{TerminalMultiplexer, TerminalShellLifecycle};

use crate::cli::MultiplexerKind;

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
///         Some(MultiplexerKind::Zellij),
///         TerminalShellLifecycle::Shell,
///     ),
///     TerminalShellLifecycle::Multiplexer(TerminalMultiplexer::Zellij)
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

/// Selects the tmux executable from [`TMUX_BINARY_ENVIRONMENT`], defaulting to `tmux` on `PATH`.
///
/// A wrapper found on `PATH`, such as a version-manager shim, adds its startup cost to every
/// tmux command, and activity scans run them continuously.
///
/// # Examples
///
/// ```
/// use mimux_infra::multiplexer::Multiplexer as _;
/// use mimux_models::TerminalMultiplexer;
/// use mimux_server::mux::{compose_driver, resolve_tmux};
///
/// let tmux = resolve_tmux(Some("/opt/tmux/bin/tmux".into())).unwrap();
/// let driver = compose_driver(TerminalMultiplexer::Tmux, tmux, "/home/user".into());
/// assert_eq!(driver.executable(), "/opt/tmux/bin/tmux");
/// ```
///
/// # Errors
///
/// Returns an error when the configured value is empty or not UTF-8.
pub fn resolve_tmux(configured: Option<OsString>) -> anyhow::Result<Tmux> {
    let Some(configured) = configured else {
        return Ok(Tmux::default());
    };
    let executable = configured
        .into_string()
        .map_err(|_| anyhow::anyhow!("{TMUX_BINARY_ENVIRONMENT} must be a UTF-8 path"))?;
    anyhow::ensure!(
        !executable.is_empty(),
        "{TMUX_BINARY_ENVIRONMENT} must name a tmux executable"
    );
    Ok(Tmux::at(executable))
}

/// Composes the application terminal port for serve mode.
///
/// # Examples
///
/// ```
/// use mimux_infra::tmux::Tmux;
/// use mimux_server::mux::compose_terminal;
///
/// let terminal = compose_terminal(None, Tmux::default(), "/home/user".into());
/// assert_eq!(std::sync::Arc::strong_count(&terminal), 1);
/// ```
#[must_use]
pub fn compose_terminal(
    lifecycle: Option<TerminalShellLifecycle>,
    tmux: Tmux,
    home: PathBuf,
) -> Arc<dyn TerminalClient> {
    match lifecycle {
        Some(TerminalShellLifecycle::Multiplexer(multiplexer)) => {
            compose_driver(multiplexer, tmux, home)
        }
        Some(TerminalShellLifecycle::Shell) => {
            Arc::new(mimux_infra::shell::LocalShellTerminalClient::default())
        }
        None => Arc::new(mimux_infra::hermetic::NullTerminalClient),
    }
}

/// Composes the selected interactive and operational multiplexer adapter.
///
/// # Examples
///
/// ```
/// use mimux_infra::tmux::Tmux;
/// use mimux_models::TerminalMultiplexer;
/// use mimux_server::mux::compose_driver;
///
/// let driver = compose_driver(
///     TerminalMultiplexer::Zellij,
///     Tmux::default(),
///     "/home/user".into(),
/// );
/// assert_eq!(driver.label(), "zellij");
/// ```
#[must_use]
pub fn compose_driver(
    multiplexer: TerminalMultiplexer,
    tmux: Tmux,
    home: PathBuf,
) -> Arc<dyn Multiplexer> {
    match multiplexer {
        TerminalMultiplexer::Tmux => Arc::new(MultiplexerAdapter::new(tmux, home)),
        TerminalMultiplexer::Zellij => Arc::new(MultiplexerAdapter::new(Zellij::default(), home)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tmux_defaults_to_the_path_and_rejects_an_empty_override() {
        let tmux = resolve_tmux(None).unwrap();
        assert_eq!(
            compose_driver(TerminalMultiplexer::Tmux, tmux, "/home/user".into()).executable(),
            "tmux"
        );
        assert!(resolve_tmux(Some(OsString::new())).is_err());
    }

    #[test]
    fn cli_override_takes_precedence_over_the_persisted_lifecycle() {
        assert_eq!(
            resolve_terminal_shell_lifecycle(
                Some(crate::cli::MultiplexerKind::Tmux),
                TerminalShellLifecycle::Multiplexer(TerminalMultiplexer::Zellij),
            ),
            TerminalShellLifecycle::Multiplexer(TerminalMultiplexer::Tmux)
        );
        assert_eq!(
            resolve_terminal_shell_lifecycle(None, TerminalShellLifecycle::Shell),
            TerminalShellLifecycle::Shell
        );
    }
}
