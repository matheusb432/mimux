//! Runtime multiplexer selection and process adapter composition.

use std::{path::PathBuf, sync::Arc};

use mimux_application::ports::TerminalClient;
use mimux_infra::multiplexer::Multiplexer;

use crate::cli::MultiplexerKind;

/// Selects the serve-mode driver from explicit mode and build policy.
///
/// # Examples
///
/// ```
/// use mimux_server::{cli::MultiplexerKind, mux::resolve_serve_kind};
///
/// assert_eq!(
///     resolve_serve_kind(None, false, false),
///     Some(MultiplexerKind::Tmux)
/// );
/// assert_eq!(resolve_serve_kind(None, true, false), None);
/// ```
#[must_use]
pub fn resolve_serve_kind(
    explicit: Option<MultiplexerKind>,
    hermetic: bool,
    debug_build: bool,
) -> Option<MultiplexerKind> {
    if hermetic {
        return None;
    }
    match explicit {
        Some(kind) => Some(kind),
        None if debug_build => None,
        None => Some(MultiplexerKind::Tmux),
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
pub fn compose_terminal(kind: Option<MultiplexerKind>, home: PathBuf) -> Arc<dyn TerminalClient> {
    match kind {
        Some(MultiplexerKind::Tmux) => Arc::new(mimux_infra::tmux::TmuxTerminalClient {
            tmux_bin: "tmux".to_owned(),
            home,
        }),
        None => Arc::new(mimux_infra::hermetic::NullTerminalClient),
    }
}

/// Composes the selected interactive and operational multiplexer adapter.
///
/// # Examples
///
/// ```
/// use mimux_server::{cli::MultiplexerKind, mux::compose_driver};
///
/// let driver = compose_driver(MultiplexerKind::Tmux, "/home/user".into());
/// assert_eq!(driver.label(), "tmux");
/// ```
#[must_use]
pub fn compose_driver(kind: MultiplexerKind, home: PathBuf) -> Box<dyn Multiplexer> {
    match kind {
        MultiplexerKind::Tmux => Box::new(mimux_infra::tmux::TmuxTerminalClient {
            tmux_bin: "tmux".to_owned(),
            home,
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn serve_selection_obeys_runtime_precedence() {
        assert_eq!(
            resolve_serve_kind(Some(crate::cli::MultiplexerKind::Tmux), false, true),
            Some(crate::cli::MultiplexerKind::Tmux)
        );
        assert_eq!(
            resolve_serve_kind(Some(crate::cli::MultiplexerKind::Tmux), true, false),
            None
        );
        assert_eq!(resolve_serve_kind(None, false, true), None);
        assert_eq!(
            resolve_serve_kind(None, false, false),
            Some(crate::cli::MultiplexerKind::Tmux)
        );
    }
}
