use std::{
    ffi::OsStr,
    io::{self, Read},
    process::{Command, ExitStatus, Output, Stdio},
    thread::JoinHandle,
    time::{Duration, Instant},
};

const TARGET: &str = "mimux_infra::child_process";
const BOUNDED_OUTPUT_BYTES_MAX: u64 = 1024 * 1024;
const BOUNDED_OUTPUT_POLL_INTERVAL_MIN: Duration = Duration::from_millis(1);
const BOUNDED_OUTPUT_POLL_INTERVAL_MAX: Duration = Duration::from_millis(10);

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

/// Runs a short-lived command, killing it when it outlives `duration_max`.
///
/// Each output stream keeps at most one mebibyte; a child that writes more blocks until the
/// deadline kills it.
pub(crate) fn run_logged_output_within(
    command: &mut Command,
    verbosity: ChildProcessVerbosity,
    duration_max: Duration,
) -> io::Result<Output> {
    let log = ChildProcessLog::for_command(command, verbosity);
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .inspect_err(|error| log.spawn_failed(error))?;
    let pid = Some(child.id());
    log.spawned(pid);
    let stdout = read_bounded_in_background(child.stdout.take());
    let stderr = read_bounded_in_background(child.stderr.take());
    let deadline = Instant::now() + duration_max;
    // Most multiplexer commands exit within a few milliseconds, so polling starts fast.
    let mut poll_interval = BOUNDED_OUTPUT_POLL_INTERVAL_MIN;
    let status = loop {
        if let Some(status) = child
            .try_wait()
            .inspect_err(|error| log.wait_failed(pid, error))?
        {
            break status;
        }
        if Instant::now() >= deadline {
            log.signaled(pid, "SIGKILL");
            child.kill()?;
            let status = child
                .wait()
                .inspect_err(|error| log.wait_failed(pid, error))?;
            log.exited(pid, &ChildExit::from(status));
            // A descendant may still hold the pipes, so the readers are left to finish alone.
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                format!("child process exceeded {duration_max:?}"),
            ));
        }
        std::thread::sleep(poll_interval);
        poll_interval = (poll_interval * 2).min(BOUNDED_OUTPUT_POLL_INTERVAL_MAX);
    };
    log.exited(pid, &ChildExit::from(status));
    while !stdout.is_finished() || !stderr.is_finished() {
        if Instant::now() >= deadline {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                format!("child process output exceeded {duration_max:?}"),
            ));
        }
        std::thread::sleep(poll_interval);
    }
    Ok(Output {
        status,
        stdout: join_reader(stdout)?,
        stderr: join_reader(stderr)?,
    })
}

fn read_bounded_in_background(
    stream: Option<impl Read + Send + 'static>,
) -> JoinHandle<io::Result<Vec<u8>>> {
    std::thread::spawn(move || {
        let mut bytes = Vec::new();
        if let Some(stream) = stream {
            stream
                .take(BOUNDED_OUTPUT_BYTES_MAX)
                .read_to_end(&mut bytes)?;
        }
        Ok(bytes)
    })
}

fn join_reader(reader: JoinHandle<io::Result<Vec<u8>>>) -> io::Result<Vec<u8>> {
    reader
        .join()
        .map_err(|_| io::Error::other("child process output reader panicked"))?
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
    fn bounded_output_captures_the_child_streams() {
        let output = run_logged_output_within(
            Command::new("sh").args(["-c", "printf out; printf err >&2; exit 3"]),
            ChildProcessVerbosity::Debug,
            Duration::from_secs(5),
        )
        .unwrap();

        assert_eq!(output.status.code(), Some(3));
        assert_eq!(output.stdout, b"out");
        assert_eq!(output.stderr, b"err");
    }

    #[cfg(unix)]
    #[test]
    fn bounded_output_kills_a_child_that_outlives_its_deadline() {
        let started = Instant::now();
        let error = run_logged_output_within(
            Command::new("sh").args(["-c", "exec sleep 30"]),
            ChildProcessVerbosity::Debug,
            Duration::from_millis(100),
        )
        .unwrap_err();

        assert_eq!(error.kind(), io::ErrorKind::TimedOut);
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    #[cfg(unix)]
    #[test]
    fn bounded_output_times_out_when_a_descendant_keeps_the_pipes_open() {
        let started = Instant::now();
        let error = run_logged_output_within(
            Command::new("sh").args(["-c", "sleep 2 &"]),
            ChildProcessVerbosity::Debug,
            Duration::from_millis(100),
        )
        .unwrap_err();

        assert_eq!(error.kind(), io::ErrorKind::TimedOut);
        assert!(started.elapsed() < Duration::from_secs(1));
    }

    #[test]
    fn logged_status_reports_a_missing_program_as_a_spawn_error() {
        let mut command = Command::new("/no/such/mimux-test-program");

        assert!(run_logged_status(&mut command, ChildProcessVerbosity::Debug).is_err());
    }
}
