//! Shared process contract for supported terminal multiplexer adapters.

use std::{
    process::{Command, ExitStatus, Output},
    time::Duration,
};

use mimux_models::terminal::{SessionName, SessionNameError};

use crate::child_process_log::{
    ChildProcessVerbosity, run_logged_answer_within, run_logged_output_within, run_logged_status,
};

mod adapter;
pub(crate) mod driver;
pub(crate) mod server_start;

pub(crate) use adapter::AttachmentRequest;
pub use adapter::MultiplexerAdapter;

/// Bounds each non-interactive multiplexer command so a wedged server fails the caller.
const COMMAND_DURATION_MAX: Duration = Duration::from_secs(3);

/// Claude Code's question dialog misreads keys that arrive together, so adapters type each
/// keystroke of an input this long after the one before; 50 ms sufficed in a disposable tmux
/// session.
pub(crate) const KEYSTROKE_INTERVAL: Duration = Duration::from_millis(80);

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
    /// Returns the stable configuration and presentation name.
    fn label(&self) -> &'static str;

    /// Returns the executable used by this adapter.
    fn executable(&self) -> &str;

    /// Returns whether the configured executable starts successfully.
    fn executable_on_path(&self) -> bool;

    /// Attaches the current terminal to a session, creating it when absent.
    ///
    /// # Errors
    ///
    /// Returns an error for an invalid name, process start failure, or unsuccessful command.
    fn attach_or_create(&self, name: &SessionName) -> Result<(), MultiplexerError>;
}

pub(crate) fn validated_session_names(raw_names: Vec<String>) -> Vec<SessionName> {
    raw_names
        .into_iter()
        .filter_map(|raw| SessionName::try_new(raw).ok())
        .collect()
}

/// Runs a non-interactive multiplexer command within [`COMMAND_DURATION_MAX`].
pub(crate) fn run_bounded(
    driver: &'static str,
    command: &mut Command,
    verbosity: ChildProcessVerbosity,
) -> Result<Output, String> {
    run_logged_output_within(command, verbosity, COMMAND_DURATION_MAX)
        .map_err(|error| format!("failed to run {driver}: {error}"))
}

/// Runs a non-interactive multiplexer command within [`COMMAND_DURATION_MAX`] whose unsuccessful
/// exit the caller reads as an answer.
pub(crate) fn run_bounded_answer(
    driver: &'static str,
    command: &mut Command,
    verbosity: ChildProcessVerbosity,
) -> Result<Output, String> {
    run_logged_answer_within(command, verbosity, COMMAND_DURATION_MAX)
        .map_err(|error| format!("failed to run {driver}: {error}"))
}

/// Describes an unsuccessful command by what it wrote to stderr, or to stdout for an executable
/// that reports failures there.
pub(crate) fn output_failure(driver: &'static str, action: &str, output: &Output) -> String {
    let stderr = String::from_utf8_lossy(&output.stderr);
    let detail = if stderr.trim().is_empty() {
        String::from_utf8_lossy(&output.stdout)
    } else {
        stderr
    };
    format!(
        "{driver} failed to {action} with {}: {}",
        output.status,
        detail.trim()
    )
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
pub(crate) mod tests {
    use super::validated_session_names;

    /// Links the shared fixture runner as `program`; it sources `<program>.fixture` beside the
    /// link.
    #[cfg(unix)]
    pub(crate) fn fixture_executable(
        program: &str,
        script: &str,
    ) -> (tempfile::TempDir, &'static str) {
        const FIXTURE_RUNNER: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/tmux");

        let directory = tempfile::tempdir().unwrap();
        let executable = directory.path().join(program);
        std::fs::write(
            directory.path().join(format!("{program}.fixture")),
            format!("{script}\n"),
        )
        .unwrap();

        // The inode passed to execve is never opened for writing by the test process. A writable
        // descriptor for a runtime-written executable can be inherited across a parallel fork and
        // cause ETXTBSY even after the creating thread closes it.
        std::os::unix::fs::symlink(FIXTURE_RUNNER, &executable).unwrap();
        // Drivers hold `&'static str` executables; each Nextest test runs in its own process.
        let executable = executable.to_string_lossy().into_owned().leak();
        (directory, executable)
    }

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
