use std::{
    ffi::OsStr,
    io,
    process::{Command, ExitStatus, Output, Stdio},
};

const TARGET: &str = "mimux_infra::child_process";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum ChildProcessVerbosity {
    Info,
    Debug,
}

macro_rules! child_event {
    ($verbosity:expr, $($field:tt)*) => {
        match $verbosity {
            ChildProcessVerbosity::Info => tracing::info!(target: TARGET, $($field)*),
            ChildProcessVerbosity::Debug => tracing::debug!(target: TARGET, $($field)*),
        }
    };
}

#[derive(Clone, Debug)]
pub(crate) struct ChildProcessLog {
    program: String,
    args: String,
    verbosity: ChildProcessVerbosity,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct ChildExit {
    pub(crate) exit_code: Option<i32>,
    pub(crate) signal: Option<String>,
    pub(crate) success: bool,
}

impl From<ExitStatus> for ChildExit {
    fn from(status: ExitStatus) -> Self {
        #[cfg(unix)]
        let signal = {
            use std::os::unix::process::ExitStatusExt as _;
            status.signal().map(|signal| signal.to_string())
        };
        #[cfg(not(unix))]
        let signal = None;
        Self {
            exit_code: status.code(),
            signal,
            success: status.success(),
        }
    }
}

impl ChildProcessLog {
    pub(crate) fn new(
        program: impl AsRef<OsStr>,
        args: impl IntoIterator<Item = impl AsRef<OsStr>>,
        verbosity: ChildProcessVerbosity,
    ) -> Self {
        Self {
            program: program.as_ref().to_string_lossy().into_owned(),
            args: args
                .into_iter()
                .map(|arg| arg.as_ref().to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .join(" "),
            verbosity,
        }
    }

    pub(crate) fn for_command(command: &Command, verbosity: ChildProcessVerbosity) -> Self {
        Self::new(command.get_program(), command.get_args(), verbosity)
    }

    pub(crate) fn for_tokio_command(
        command: &tokio::process::Command,
        verbosity: ChildProcessVerbosity,
    ) -> Self {
        Self::for_command(command.as_std(), verbosity)
    }

    pub(crate) fn spawned(&self, pid: Option<u32>) {
        child_event!(
            self.verbosity,
            program = %self.program,
            args = %self.args,
            pid,
            "child process spawned"
        );
    }

    pub(crate) fn spawn_failed(&self, error: &io::Error) {
        tracing::warn!(
            target: TARGET,
            program = %self.program,
            args = %self.args,
            %error,
            "child process spawn failed"
        );
    }

    pub(crate) fn signaled(&self, pid: Option<u32>, signal: &'static str) {
        tracing::info!(
            target: TARGET,
            program = %self.program,
            args = %self.args,
            pid,
            signal,
            "child process signaled"
        );
    }

    pub(crate) fn exited(&self, pid: Option<u32>, exit: &ChildExit) {
        if exit.success {
            child_event!(
                self.verbosity,
                program = %self.program,
                args = %self.args,
                pid,
                exit_code = exit.exit_code,
                "child process exited"
            );
        } else {
            tracing::warn!(
                target: TARGET,
                program = %self.program,
                args = %self.args,
                pid,
                exit_code = exit.exit_code,
                signal = exit.signal.as_deref(),
                "child process exited unsuccessfully"
            );
        }
    }

    pub(crate) fn wait_failed(&self, pid: Option<u32>, error: &io::Error) {
        tracing::warn!(
            target: TARGET,
            program = %self.program,
            args = %self.args,
            pid,
            %error,
            "child process wait failed"
        );
    }
}

pub(crate) fn run_logged_output(
    command: &mut Command,
    verbosity: ChildProcessVerbosity,
) -> io::Result<Output> {
    let log = ChildProcessLog::for_command(command, verbosity);
    let child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .inspect_err(|error| log.spawn_failed(error))?;
    let pid = Some(child.id());
    log.spawned(pid);
    let output = child
        .wait_with_output()
        .inspect_err(|error| log.wait_failed(pid, error))?;
    log.exited(pid, &ChildExit::from(output.status));
    Ok(output)
}

pub(crate) fn run_logged_status(
    command: &mut Command,
    verbosity: ChildProcessVerbosity,
) -> io::Result<ExitStatus> {
    let log = ChildProcessLog::for_command(command, verbosity);
    let mut child = command
        .spawn()
        .inspect_err(|error| log.spawn_failed(error))?;
    let pid = Some(child.id());
    log.spawned(pid);
    let status = child
        .wait()
        .inspect_err(|error| log.wait_failed(pid, error))?;
    log.exited(pid, &ChildExit::from(status));
    Ok(status)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_the_program_and_arguments_of_a_command() {
        let mut command = Command::new("systemd-run");
        command.args(["--user", "--", "tmux", "new-session", "-s", "work"]);

        let log = ChildProcessLog::for_command(&command, ChildProcessVerbosity::Info);

        assert_eq!(log.program, "systemd-run");
        assert_eq!(log.args, "--user -- tmux new-session -s work");
    }

    #[cfg(unix)]
    #[test]
    fn logged_output_captures_the_child_streams() {
        let mut command = Command::new("sh");
        command.args(["-c", "printf out; printf err >&2; exit 3"]);

        let output = run_logged_output(&mut command, ChildProcessVerbosity::Info).unwrap();

        assert_eq!(output.stdout, b"out");
        assert_eq!(output.stderr, b"err");
        assert_eq!(
            ChildExit::from(output.status),
            ChildExit {
                exit_code: Some(3),
                signal: None,
                success: false,
            }
        );
    }

    #[cfg(unix)]
    #[test]
    fn logged_status_reports_a_missing_program_as_a_spawn_error() {
        let mut command = Command::new("/no/such/mimux-test-program");

        assert!(run_logged_status(&mut command, ChildProcessVerbosity::Debug).is_err());
    }
}
