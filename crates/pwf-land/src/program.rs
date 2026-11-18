//! Runs one external program within a time limit and stops it, with everything it started, when
//! the limit passes.

use std::{
    ffi::OsString,
    io,
    path::{Path, PathBuf},
    process::{ExitStatus, Stdio},
    time::Duration,
};

use tokio::io::{AsyncRead, AsyncReadExt as _, AsyncWriteExt as _};

/// Between TERM and KILL, long enough for a process to clean up after itself.
const TERMINATION_GRACE: Duration = Duration::from_secs(5);
/// Keeps memory bounded when a program writes far more than land reads from it.
const OUTPUT_BYTES_MAX: usize = 1024 * 1024;
const READ_CHUNK_BYTES: usize = 8 * 1024;

#[derive(Debug, thiserror::Error)]
pub enum ProgramError {
    #[error("could not run {program}: {source}")]
    Unavailable {
        program: String,
        #[source]
        source: io::Error,
    },
    #[error("`{command}` did not finish within {} seconds", duration_max.as_secs())]
    TimedOut {
        command: String,
        duration_max: Duration,
    },
}

/// What a finished program wrote; each stream keeps at most its last [`OUTPUT_BYTES_MAX`] bytes.
#[derive(Debug)]
pub(crate) struct ProgramOutput {
    pub status: ExitStatus,
    pub stdout: String,
    pub stderr: String,
}

impl ProgramOutput {
    /// The last non-empty line of standard error, or the exit status when there is none.
    pub(crate) fn failure_reason(&self) -> String {
        last_line(&self.stderr)
            .or_else(|| last_line(&self.stdout))
            .map_or_else(|| self.status.to_string(), str::to_string)
    }
}

fn last_line(text: &str) -> Option<&str> {
    text.lines().map(str::trim).rfind(|line| !line.is_empty())
}

/// One program invocation; its environment is this process's, plus `environment`.
pub(crate) struct Program {
    program: OsString,
    arguments: Vec<OsString>,
    directory: Option<PathBuf>,
    environment: Vec<(OsString, OsString)>,
    input: Option<Vec<u8>>,
    duration_max: Duration,
    echo: bool,
}

impl Program {
    pub(crate) fn new(program: impl Into<OsString>, duration_max: Duration) -> Self {
        Self {
            program: program.into(),
            arguments: Vec::new(),
            directory: None,
            environment: Vec::new(),
            input: None,
            duration_max,
            echo: false,
        }
    }

    pub(crate) fn arguments<Argument: Into<OsString>>(
        mut self,
        arguments: impl IntoIterator<Item = Argument>,
    ) -> Self {
        self.arguments.extend(arguments.into_iter().map(Into::into));
        self
    }

    pub(crate) fn directory(mut self, directory: &Path) -> Self {
        self.directory = Some(directory.to_path_buf());
        self
    }

    pub(crate) fn environment(mut self, name: &str, value: &str) -> Self {
        self.environment.push((name.into(), value.into()));
        self
    }

    pub(crate) fn input(mut self, input: impl Into<Vec<u8>>) -> Self {
        self.input = Some(input.into());
        self
    }

    /// Copies everything the program writes to this process's standard error as it arrives, so
    /// a caller watching a long command sees its progress.
    pub(crate) fn echo(mut self) -> Self {
        self.echo = true;
        self
    }

    fn description(&self) -> String {
        std::iter::once(&self.program)
            .chain(&self.arguments)
            .map(|part| part.to_string_lossy())
            .collect::<Vec<_>>()
            .join(" ")
    }

    pub(crate) async fn run(self) -> Result<ProgramOutput, ProgramError> {
        let mut command = std::process::Command::new(&self.program);
        command
            .args(&self.arguments)
            .envs(self.environment.iter().map(|(name, value)| (name, value)))
            .stdin(if self.input.is_some() {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if let Some(directory) = &self.directory {
            command.current_dir(directory);
        }
        lead_process_group(&mut command);
        let mut child = tokio::process::Command::from(command)
            .kill_on_drop(true)
            .spawn()
            .map_err(|source| ProgramError::Unavailable {
                program: self.program.to_string_lossy().into_owned(),
                source,
            })?;
        let process_id = child.id();
        let stdin = child.stdin.take();
        let stdout = child.stdout.take();
        let stderr = child.stderr.take();
        let input = self.input.clone();
        let echo = self.echo;
        let finished = tokio::time::timeout(self.duration_max, async {
            let ((), stdout, stderr, status) = tokio::join!(
                write_input(stdin, input),
                read_tail(stdout, echo),
                read_tail(stderr, echo),
                child.wait(),
            );
            Ok::<_, io::Error>(ProgramOutput {
                status: status?,
                stdout: String::from_utf8_lossy(&stdout?).into_owned(),
                stderr: String::from_utf8_lossy(&stderr?).into_owned(),
            })
        })
        .await;
        let Ok(output) = finished else {
            terminate(&mut child, process_id).await;
            return Err(ProgramError::TimedOut {
                command: self.description(),
                duration_max: self.duration_max,
            });
        };
        output.map_err(|source| ProgramError::Unavailable {
            program: self.program.to_string_lossy().into_owned(),
            source,
        })
    }
}

/// A program that exits without reading its input closes the pipe; its exit status reports what
/// went wrong, so a failed write is not one.
async fn write_input(stdin: Option<tokio::process::ChildStdin>, input: Option<Vec<u8>>) {
    if let (Some(mut stdin), Some(input)) = (stdin, input) {
        let _ = stdin.write_all(&input).await;
    }
}

/// Reads a stream to its end, keeping its last [`OUTPUT_BYTES_MAX`] bytes.
async fn read_tail(stream: Option<impl AsyncRead + Unpin>, echo: bool) -> io::Result<Vec<u8>> {
    let Some(mut stream) = stream else {
        return Ok(Vec::new());
    };
    let mut kept = Vec::new();
    let mut chunk = vec![0; READ_CHUNK_BYTES];
    let mut echoed = tokio::io::stderr();
    loop {
        let read = stream.read(&mut chunk).await?;
        if read == 0 {
            return Ok(kept);
        }
        if echo {
            let _ = echoed.write_all(&chunk[..read]).await;
        }
        kept.extend_from_slice(&chunk[..read]);
        if kept.len() > OUTPUT_BYTES_MAX {
            kept.drain(..kept.len() - OUTPUT_BYTES_MAX);
        }
    }
}

/// Makes the program lead a new process group, which is how [`terminate`] reaches what it starts.
#[cfg(unix)]
fn lead_process_group(command: &mut std::process::Command) {
    use std::os::unix::process::CommandExt as _;

    command.process_group(0);
}

#[cfg(not(unix))]
fn lead_process_group(_command: &mut std::process::Command) {}

#[cfg(unix)]
async fn terminate(child: &mut tokio::process::Child, process_id: Option<u32>) {
    const POLL_INTERVAL: Duration = Duration::from_millis(50);

    if let Some(group) = process_id.and_then(|id| libc::pid_t::try_from(id).ok()) {
        signal_process_group(group, libc::SIGTERM);
        let deadline = tokio::time::Instant::now() + TERMINATION_GRACE;
        while tokio::time::Instant::now() < deadline && signal_process_group(group, 0) {
            // An unreaped leader keeps its group alive.
            let _ = child.try_wait();
            tokio::time::sleep(POLL_INTERVAL).await;
        }
        signal_process_group(group, libc::SIGKILL);
    }
    let _ = child.wait().await;
}

/// Returns whether the group exists; signal 0 only checks that.
#[cfg(unix)]
fn signal_process_group(group: libc::pid_t, signal: libc::c_int) -> bool {
    // SAFETY: `kill` takes plain integers and accesses no memory. A negative ID names a group.
    unsafe { libc::kill(-group, signal) == 0 }
}

#[cfg(not(unix))]
async fn terminate(child: &mut tokio::process::Child, _process_id: Option<u32>) {
    let _ = child.kill().await;
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_program_past_its_limit_is_stopped_with_its_children() {
        let directory = tempfile::tempdir().unwrap();
        let marker = directory.path().join("child-survived");
        let script = format!("(sleep 2; touch '{}') & sleep 30", marker.display());
        let error = Program::new("sh", Duration::from_millis(200))
            .arguments(["-c", &script])
            .run()
            .await
            .unwrap_err();
        assert!(matches!(error, ProgramError::TimedOut { .. }), "{error}");
        tokio::time::sleep(Duration::from_secs(3)).await;
        assert!(!marker.exists());
    }

    #[tokio::test]
    async fn input_reaches_the_program_and_failures_name_their_last_line() {
        let output = Program::new("sh", Duration::from_secs(10))
            .arguments(["-c", "cat; echo first >&2; echo 'second line' >&2; exit 3"])
            .input("from stdin")
            .run()
            .await
            .unwrap();
        assert_eq!(output.stdout, "from stdin");
        assert_eq!(output.status.code(), Some(3));
        assert_eq!(output.failure_reason(), "second line");
    }
}
