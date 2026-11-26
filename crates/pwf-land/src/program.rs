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
/// How long reading goes on after the program exits, for a process it left behind that still
/// holds its output, such as a background job a hook started.
const OUTPUT_DRAIN_AFTER_EXIT_MAX: Duration = Duration::from_millis(500);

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
            .stdin(Stdio::null())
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
        let stdout = child.stdout.take();
        let stderr = child.stderr.take();
        let echo = self.echo;
        let (mut stdout_tail, mut stderr_tail) = (Vec::new(), Vec::new());
        let finished = tokio::time::timeout(self.duration_max, async {
            let mut reading = std::pin::pin!(async {
                tokio::try_join!(
                    read_tail(stdout, &mut stdout_tail, echo),
                    read_tail(stderr, &mut stderr_tail, echo),
                )
                .map(drop)
            });
            let status = tokio::select! {
                status = child.wait() => {
                    if let Ok(read) =
                        tokio::time::timeout(OUTPUT_DRAIN_AFTER_EXIT_MAX, &mut reading).await
                    {
                        read?;
                    }
                    status?
                }
                read = &mut reading => {
                    read?;
                    child.wait().await?
                }
            };
            Ok::<_, io::Error>(status)
        })
        .await;
        let Ok(status) = finished else {
            terminate(&mut child, process_id).await;
            return Err(ProgramError::TimedOut {
                command: self.description(),
                duration_max: self.duration_max,
            });
        };
        let status = status.map_err(|source| ProgramError::Unavailable {
            program: self.program.to_string_lossy().into_owned(),
            source,
        })?;
        Ok(ProgramOutput {
            status,
            stdout: String::from_utf8_lossy(&stdout_tail).into_owned(),
            stderr: String::from_utf8_lossy(&stderr_tail).into_owned(),
        })
    }
}

/// Reads a stream to its end into `kept`, keeping its last [`OUTPUT_BYTES_MAX`] bytes there even
/// when reading stops early.
async fn read_tail(
    stream: Option<impl AsyncRead + Unpin>,
    kept: &mut Vec<u8>,
    echo: bool,
) -> io::Result<()> {
    let Some(mut stream) = stream else {
        return Ok(());
    };
    let mut chunk = vec![0; READ_CHUNK_BYTES];
    let mut echoed = tokio::io::stderr();
    loop {
        let read = stream.read(&mut chunk).await?;
        if read == 0 {
            return Ok(());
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
    async fn a_process_left_holding_the_output_does_not_hold_up_the_result() {
        let started = std::time::Instant::now();
        let output = Program::new("sh", Duration::from_secs(10))
            .arguments(["-c", "echo landed; sleep 30 &"])
            .run()
            .await
            .unwrap();
        assert!(output.status.success());
        assert_eq!(output.stdout, "landed\n");
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "took {:?}",
            started.elapsed()
        );
    }

    #[tokio::test]
    async fn output_reaches_the_caller_and_failures_name_their_last_line() {
        let output = Program::new("sh", Duration::from_secs(10))
            .arguments([
                "-c",
                "echo out; echo first >&2; echo 'second line' >&2; exit 3",
            ])
            .run()
            .await
            .unwrap();
        assert_eq!(output.stdout, "out\n");
        assert_eq!(output.status.code(), Some(3));
        assert_eq!(output.failure_reason(), "second line");
    }
}
