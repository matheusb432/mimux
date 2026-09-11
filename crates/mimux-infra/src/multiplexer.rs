//! Shared process contract for supported terminal multiplexer adapters.

use std::process::{Command, ExitStatus};

use mimux_models::terminal::{SessionName, SessionNameError};

use crate::child_process_log::{ChildProcessVerbosity, run_logged_status};

/// Reports a terminal multiplexer command failure.
///
/// # Examples
///
/// ```
/// use mimux_infra::multiplexer::MultiplexerError;
/// use mimux_models::terminal::SessionName;
///
/// let error = SessionName::try_new(String::new()).map_err(MultiplexerError::from);
/// assert!(matches!(error, Err(MultiplexerError::Name(_))));
/// ```
#[derive(Debug, thiserror::Error)]
pub enum MultiplexerError {
    #[error("invalid session name")]
    Name(#[from] SessionNameError),
    #[error("failed to start {driver}: {source}")]
    Start {
        driver: &'static str,
        #[source]
        source: std::io::Error,
    },
    #[error("{driver} exited with {status}")]
    Exit {
        driver: &'static str,
        status: ExitStatus,
    },
}

/// Defines the process operations shared by concrete multiplexer adapters.
///
/// # Examples
///
/// ```
/// use mimux_infra::multiplexer::Multiplexer;
///
/// fn driver_label(driver: &dyn Multiplexer) -> &'static str {
///     driver.label()
/// }
/// ```
pub trait Multiplexer: mimux_application::ports::TerminalClient {
    /// Lists currently available sessions for interactive CLI presentation.
    fn live_sessions(&self) -> Vec<SessionName>;

    /// Returns the stable configuration and presentation name.
    fn label(&self) -> &'static str;

    /// Returns the executable used by this adapter.
    fn executable(&self) -> &str;

    /// Returns whether the configured executable starts successfully.
    fn executable_on_path(&self) -> bool {
        run_logged_status(
            Command::new(self.executable())
                .arg("--version")
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null()),
            ChildProcessVerbosity::Debug,
        )
        .is_ok_and(|status| status.success())
    }

    /// Attaches the current terminal to a session, creating it when absent.
    ///
    /// # Errors
    ///
    /// Returns an error for an invalid name, process start failure, or unsuccessful command.
    fn attach_or_create(&self, raw_name: &str) -> Result<(), MultiplexerError>;
}

pub(crate) fn validated_session_names(raw_names: Vec<String>) -> Vec<SessionName> {
    raw_names
        .into_iter()
        .filter_map(|raw| {
            SessionName::try_new(raw.clone())
                .ok()
                .filter(|name| name.as_ref() == raw)
        })
        .collect()
}

pub(crate) fn run_interactive(
    driver: &'static str,
    command: &mut Command,
) -> Result<(), MultiplexerError> {
    let status = run_logged_status(command, ChildProcessVerbosity::Info)
        .map_err(|source| MultiplexerError::Start { driver, source })?;
    if !status.success() {
        return Err(MultiplexerError::Exit { driver, status });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::validated_session_names;

    #[test]
    fn discovered_names_keep_only_exact_valid_identities() {
        let names = validated_session_names(vec![
            "work".to_owned(),
            "bad.name".to_owned(),
            " trimmed ".to_owned(),
            String::new(),
        ]);

        assert_eq!(
            names.iter().map(AsRef::<str>::as_ref).collect::<Vec<_>>(),
            ["work"]
        );
    }
}
