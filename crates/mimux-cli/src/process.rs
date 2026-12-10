use std::{
    ffi::OsStr,
    io::{self, Write as _},
    process::{Child, ExitStatus, Stdio},
    thread,
    time::{Duration, Instant},
};

use wait_timeout::ChildExt as _;

/// Runs child commands and captures their output within one total time budget.
pub struct CommandRunner {
    budget: Duration,
    deadline: Instant,
}

impl CommandRunner {
    /// Starts a `budget` that every later [`Self::run`] call draws from.
    pub fn new(budget: Duration) -> Self {
        Self {
            budget,
            deadline: Instant::now() + budget,
        }
    }

    pub fn run(
        &self,
        program: impl AsRef<OsStr>,
        arguments: &[String],
        environment: &[(&str, String)],
    ) -> Result<CommandOutput, Error> {
        self.run_with_input(program, arguments, environment, None)
    }

    /// Runs `program` as [`Self::run`] does, writing `input`, when given, to its standard input
    /// and then closing it.
    pub fn run_with_input(
        &self,
        program: impl AsRef<OsStr>,
        arguments: &[String],
        environment: &[(&str, String)],
        input: Option<&[u8]>,
    ) -> Result<CommandOutput, Error> {
        let program = program.as_ref();
        let command_display = command_display(program, arguments);
        let mut command = std::process::Command::new(program);
        command
            .args(arguments)
            .envs(environment.iter().map(|(name, value)| (name, value)))
            .stdin(if input.is_some() {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = command.spawn().map_err(|source| Error::Spawn {
            command: command_display.clone(),
            source,
        })?;
        let stdout = child.stdout.take().ok_or_else(|| Error::Capture {
            command: command_display.clone(),
            stream: "stdout",
        })?;
        let stderr = child.stderr.take().ok_or_else(|| Error::Capture {
            command: command_display.clone(),
            stream: "stderr",
        })?;
        let stdout_reader = read_in_background(stdout);
        let stderr_reader = read_in_background(stderr);
        if let Some(input) = input
            && let Err(error) = write_input(&mut child, input, &command_display)
        {
            let _ = child.kill();
            let _ = child.wait();
            return Err(error);
        }

        let Some(status) = child
            .wait_timeout(self.deadline.saturating_duration_since(Instant::now()))
            .map_err(|source| Error::Wait {
                command: command_display.clone(),
                source,
            })?
        else {
            let _ = child.kill();
            let _ = child.wait();
            return Err(Error::Timeout {
                command: command_display,
                seconds: self.budget.as_secs(),
            });
        };

        while !stdout_reader.is_finished() || !stderr_reader.is_finished() {
            let remaining = self.deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err(Error::Timeout {
                    command: command_display,
                    seconds: self.budget.as_secs(),
                });
            }
            thread::sleep(remaining.min(Duration::from_millis(10)));
        }
        let stdout = join_reader(stdout_reader, &command_display, "stdout")?;
        let stderr = join_reader(stderr_reader, &command_display, "stderr")?;
        Ok(CommandOutput {
            status,
            stdout: String::from_utf8_lossy_owned(stdout),
            stderr: String::from_utf8_lossy_owned(stderr),
        })
    }
}

pub struct CommandOutput {
    pub status: ExitStatus,
    pub stdout: String,
    pub stderr: String,
}

impl CommandOutput {
    pub fn diagnostic(&self) -> String {
        let stderr = self.stderr.trim();
        if !stderr.is_empty() {
            return stderr.to_owned();
        }
        let stdout = self.stdout.trim();
        if !stdout.is_empty() {
            return stdout.to_owned();
        }
        format!("process exited with {}", self.status)
    }
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("could not start `{command}`: {source}")]
    Spawn {
        command: String,
        #[source]
        source: io::Error,
    },
    #[error("could not wait for `{command}`: {source}")]
    Wait {
        command: String,
        #[source]
        source: io::Error,
    },
    #[error("`{command}` did not return within the {seconds}-second command budget")]
    Timeout { command: String, seconds: u64 },
    #[error("could not capture {stream} from `{command}")]
    Capture {
        command: String,
        stream: &'static str,
    },
    #[error("could not read {stream} from `{command}`: {source}")]
    Read {
        command: String,
        stream: &'static str,
        #[source]
        source: io::Error,
    },
    #[error("could not write stdin of `{command}`: {source}")]
    Write {
        command: String,
        #[source]
        source: io::Error,
    },
    #[error("the {stream} reader for `{command}` stopped unexpectedly")]
    ReaderStopped {
        command: String,
        stream: &'static str,
    },
}

/// Writes `input` to the child's standard input and closes it; a child that exited or closed
/// its input before reading it all reports its own failure.
fn write_input(child: &mut Child, input: &[u8], command: &str) -> Result<(), Error> {
    let mut stdin = child.stdin.take().ok_or_else(|| Error::Capture {
        command: command.to_owned(),
        stream: "stdin",
    })?;
    match stdin.write_all(input) {
        Err(error) if error.kind() != io::ErrorKind::BrokenPipe => Err(Error::Write {
            command: command.to_owned(),
            source: error,
        }),
        _ => Ok(()),
    }
}

fn read_in_background(
    mut stream: impl io::Read + Send + 'static,
) -> thread::JoinHandle<io::Result<Vec<u8>>> {
    thread::spawn(move || {
        let mut bytes = Vec::new();
        stream.read_to_end(&mut bytes)?;
        Ok(bytes)
    })
}

fn join_reader(
    reader: thread::JoinHandle<io::Result<Vec<u8>>>,
    command: &str,
    stream: &'static str,
) -> Result<Vec<u8>, Error> {
    reader
        .join()
        .map_err(|_| Error::ReaderStopped {
            command: command.to_owned(),
            stream,
        })?
        .map_err(|source| Error::Read {
            command: command.to_owned(),
            stream,
            source,
        })
}

fn command_display(program: &OsStr, arguments: &[String]) -> String {
    std::iter::once(program.to_string_lossy())
        .chain(arguments.iter().map(Into::into))
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    fn expect_descendant_output_timeout(script: &str) {
        let runner = CommandRunner::new(Duration::from_millis(100));
        let started = Instant::now();
        let result = runner.run("sh", &["-c".to_owned(), script.to_owned()], &[]);

        assert!(matches!(result, Err(Error::Timeout { .. })));
        assert!(started.elapsed() < Duration::from_secs(1));
    }

    #[test]
    fn input_reaches_the_command_and_then_ends() {
        let runner = CommandRunner::new(Duration::from_secs(5));

        let output = runner
            .run_with_input(
                "sh",
                &["-c".to_owned(), "cat; echo end".to_owned()],
                &[],
                Some(b"1234"),
            )
            .unwrap();

        assert!(output.status.success());
        assert_eq!(output.stdout, "1234end\n");
    }

    #[test]
    fn deadline_bounds_output_after_the_root_exits() {
        expect_descendant_output_timeout("sleep 2 &");
    }

    #[test]
    fn deadline_bounds_output_after_the_root_is_killed() {
        expect_descendant_output_timeout("sleep 2 & wait");
    }
}
