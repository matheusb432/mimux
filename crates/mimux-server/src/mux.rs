//! Runtime multiplexer selection and process adapter composition.

use std::{path::PathBuf, sync::Arc};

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

/// Composes the application terminal port for serve mode.
///
/// # Examples
///
/// ```
/// use mimux_server::mux::compose_terminal;
///
/// let terminal = compose_terminal(None, "/home/user".into());
/// assert_eq!(std::sync::Arc::strong_count(&terminal), 1);
/// ```
#[must_use]
pub fn compose_terminal(
    lifecycle: Option<TerminalShellLifecycle>,
    home: PathBuf,
) -> Arc<dyn TerminalClient> {
    match lifecycle {
        Some(TerminalShellLifecycle::Multiplexer(multiplexer)) => compose_driver(multiplexer, home),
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
/// use mimux_models::TerminalMultiplexer;
/// use mimux_server::mux::compose_driver;
///
/// let driver = compose_driver(TerminalMultiplexer::Zellij, "/home/user".into());
/// assert_eq!(driver.label(), "zellij");
/// ```
#[must_use]
pub fn compose_driver(multiplexer: TerminalMultiplexer, home: PathBuf) -> Arc<dyn Multiplexer> {
    match multiplexer {
        TerminalMultiplexer::Tmux => Arc::new(MultiplexerAdapter::new(Tmux::default(), home)),
        TerminalMultiplexer::Zellij => Arc::new(MultiplexerAdapter::new(Zellij::default(), home)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
