mod reader;

use std::{
    ffi::OsStr,
    process::{Child, Command, Stdio},
    sync::mpsc::{Receiver, RecvTimeoutError},
    thread,
    time::{Duration, Instant},
};

use reader::{ReaderFailure, start_response_reader, start_stderr_tail};
use serde_json::{Value, json};
use tokio::{io::AsyncWriteExt as _, process::ChildStdin, runtime::Runtime};

use super::{CodexAppServerError, CodexAppServerOperation};

const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);
/// Bounds the whole exchange, so that a slow app-server cannot take every request's full timeout.
const PREPARATION_TIMEOUT: Duration = Duration::from_secs(30);
const SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(2);
const SHUTDOWN_POLL_INTERVAL: Duration = Duration::from_millis(10);
/// The stderr reader finishes right after the process dies unless a descendant still holds the
/// pipe.
const STDERR_TAIL_WAIT_MAX: Duration = Duration::from_millis(200);

/// How long one preparation may wait for its app-server.
#[derive(Debug, Clone, Copy)]
pub(in crate::task::session::launch) struct AppServerLimits {
    pub(in crate::task::session::launch) request: Duration,
    pub(in crate::task::session::launch) preparation: Duration,
}

impl Default for AppServerLimits {
    fn default() -> Self {
        Self {
            request: REQUEST_TIMEOUT,
            preparation: PREPARATION_TIMEOUT,
        }
    }
}

pub(super) struct AppServerStartFailure {
    pub(super) primary: CodexAppServerError,
    pub(super) shutdown: Option<CodexAppServerError>,
}

/// Kills and reaps its child when dropped, so that even a panic leaves no app-server behind.
struct AppServerProcess {
    child: Child,
    stopped: bool,
    runtime: Option<Runtime>,
}

impl AppServerProcess {
    fn stop(&mut self) -> Result<(), CodexAppServerError> {
        if self.stopped {
            return Ok(());
        }
        self.stopped = true;
        let started = Instant::now();
        let shutdown = terminate_and_reap(&mut self.child);
        if let Some(runtime) = self.runtime.take() {
            // Windows pipe writes use blocking workers. A descendant holding stdin may keep one
            // blocked after the app-server dies; the CLI must still be able to report its timeout.
            runtime.shutdown_timeout(SHUTDOWN_TIMEOUT.saturating_sub(started.elapsed()));
        }
        shutdown
    }
}

impl Drop for AppServerProcess {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}

pub(super) struct AppServerClient {
    process: AppServerProcess,
    stdin: Option<ChildStdin>,
    responses: Receiver<Result<Value, ReaderFailure>>,
    stderr_tail: Receiver<Vec<u8>>,
    request_id_next: u64,
    request_timeout: Duration,
    preparation_deadline: Instant,
}

/// How an app-server stopped, with what it last wrote to stderr still available.
pub(super) struct StoppedAppServer {
    pub(super) shutdown: Result<(), CodexAppServerError>,
    stderr_tail: Receiver<Vec<u8>>,
}

impl StoppedAppServer {
    pub(super) fn stderr_tail(&self) -> Option<String> {
        let tail = self.stderr_tail.recv_timeout(STDERR_TAIL_WAIT_MAX).ok()?;
        let tail = String::from_utf8_lossy(&tail);
        let tail = tail.trim();
        (!tail.is_empty()).then(|| tail.replace('\n', " | "))
    }

    #[cfg(all(test, unix))]
    pub(super) fn for_test(shutdown: Result<(), CodexAppServerError>) -> Self {
        let (_, stderr_tail) = std::sync::mpsc::sync_channel(1);
        Self {
            shutdown,
            stderr_tail,
        }
    }
}

impl AppServerClient {
    pub(super) fn start(
        program: &OsStr,
        limits: AppServerLimits,
    ) -> Result<Self, AppServerStartFailure> {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|error| AppServerStartFailure {
                primary: CodexAppServerError::ProcessStart {
                    message: error.to_string(),
                },
                shutdown: None,
            })?;
        let mut child = Command::new(program)
            .args(["app-server", "--stdio"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|error| AppServerStartFailure {
                primary: CodexAppServerError::ProcessStart {
                    message: error.to_string(),
                },
                shutdown: None,
            })?;
        let pipes = (child.stdin.take(), child.stdout.take(), child.stderr.take());
        let mut process = AppServerProcess {
            child,
            stopped: false,
            runtime: None,
        };
        let (Some(stdin), Some(stdout), Some(stderr)) = pipes else {
            return Err(fail_started_process(
                &mut process,
                "app-server pipes are unavailable".to_string(),
            ));
        };
        let stdin = {
            let _entered = runtime.enter();
            ChildStdin::from_std(stdin)
        };
        process.runtime = Some(runtime);
        let stdin = stdin.map_err(|error| fail_started_process(&mut process, error.to_string()))?;
        let readers = start_response_reader(stdout).and_then(|responses| {
            start_stderr_tail(stderr).map(|stderr_tail| (responses, stderr_tail))
        });
        let (responses, stderr_tail) = match readers {
            Ok(readers) => readers,
            Err(error) => {
                return Err(fail_started_process(
                    &mut process,
                    format!("app-server readers could not start: {error}"),
                ));
            }
        };

        Ok(Self {
            process,
            stdin: Some(stdin),
            responses,
            stderr_tail,
            request_id_next: 0,
            request_timeout: limits.request,
            preparation_deadline: Instant::now() + limits.preparation,
        })
    }

    pub(super) fn initialize(&mut self) -> Result<(), CodexAppServerError> {
        self.request(
            CodexAppServerOperation::Initialize,
            "initialize",
            &json!({
                "clientInfo": {
                    "name": "pwf",
                    "title": "pwf Codex session preparation",
                    "version": env!("CARGO_PKG_VERSION")
                },
                "capabilities": {
                    "experimentalApi": true
                }
            }),
        )?;
        self.notify(
            CodexAppServerOperation::Initialize,
            "initialized",
            &json!({}),
        )
    }

    pub(super) fn request(
        &mut self,
        operation: CodexAppServerOperation,
        method: &str,
        params: &Value,
    ) -> Result<Value, CodexAppServerError> {
        let request_id = self.request_id_next;
        self.request_id_next += 1;
        let started = Instant::now();
        let deadline = (started + self.request_timeout).min(self.preparation_deadline);
        self.write_json(
            operation,
            &json!({
                "method": method,
                "id": request_id,
                "params": params
            }),
            started,
            deadline,
        )?;
        wait_for_response(&self.responses, operation, request_id, started, deadline)
    }

    fn notify(
        &mut self,
        operation: CodexAppServerOperation,
        method: &str,
        params: &Value,
    ) -> Result<(), CodexAppServerError> {
        self.write_json(
            operation,
            &json!({
                "method": method,
                "params": params
            }),
            Instant::now(),
            self.preparation_deadline,
        )
    }

    fn write_json(
        &mut self,
        operation: CodexAppServerOperation,
        value: &Value,
        started: Instant,
        deadline: Instant,
    ) -> Result<(), CodexAppServerError> {
        let stdin = self
            .stdin
            .as_mut()
            .ok_or_else(|| CodexAppServerError::Transport {
                operation,
                message: "app-server stdin is closed".to_string(),
            })?;
        let mut message =
            serde_json::to_vec(value).map_err(|error| CodexAppServerError::Transport {
                operation,
                message: error.to_string(),
            })?;
        message.push(b'\n');
        self.process
            .runtime
            .as_ref()
            .ok_or_else(|| CodexAppServerError::Transport {
                operation,
                message: "app-server I/O runtime is stopped".to_string(),
            })?
            .block_on(async {
                tokio::time::timeout_at(tokio::time::Instant::from_std(deadline), async {
                    stdin.write_all(&message).await?;
                    stdin.flush().await
                })
                .await
            })
            .map_err(|_| CodexAppServerError::Timeout {
                operation,
                waited: started.elapsed(),
            })?
            .map_err(|error| CodexAppServerError::Transport {
                operation,
                message: error.to_string(),
            })
    }

    pub(super) fn shutdown(mut self) -> StoppedAppServer {
        let shutdown = self.process.stop();
        drop(self.stdin.take());
        StoppedAppServer {
            shutdown,
            stderr_tail: self.stderr_tail,
        }
    }
}

fn wait_for_response(
    responses: &Receiver<Result<Value, ReaderFailure>>,
    operation: CodexAppServerOperation,
    request_id: u64,
    started: Instant,
    deadline: Instant,
) -> Result<Value, CodexAppServerError> {
    let timed_out = || CodexAppServerError::Timeout {
        operation,
        waited: started.elapsed(),
    };
    loop {
        let timeout = deadline
            .checked_duration_since(Instant::now())
            .ok_or_else(timed_out)?;
        let received = match responses.recv_timeout(timeout) {
            Ok(received) => received,
            Err(RecvTimeoutError::Timeout) => return Err(timed_out()),
            Err(RecvTimeoutError::Disconnected) => Err(ReaderFailure::Closed),
        };
        if let Some(outcome) = decode_received_response(received, operation, request_id) {
            return outcome;
        }
    }
}

fn decode_received_response(
    received: Result<Value, ReaderFailure>,
    operation: CodexAppServerOperation,
    request_id: u64,
) -> Option<Result<Value, CodexAppServerError>> {
    match received {
        Ok(response) => matching_response(&response, operation, request_id),
        Err(ReaderFailure::Transport(message)) => {
            Some(Err(CodexAppServerError::Transport { operation, message }))
        }
        Err(ReaderFailure::Malformed(message)) => {
            Some(Err(CodexAppServerError::MalformedResponse {
                operation,
                message,
            }))
        }
        Err(ReaderFailure::ResponseLineBytesLimitExceeded { bytes_max }) => {
            Some(Err(CodexAppServerError::MalformedResponse {
                operation,
                message: format!("response line exceeds {bytes_max}-byte limit"),
            }))
        }
        Err(ReaderFailure::Closed) => Some(Err(CodexAppServerError::Transport {
            operation,
            message: "app-server closed stdout".to_string(),
        })),
    }
}

fn matching_response(
    response: &Value,
    operation: CodexAppServerOperation,
    request_id: u64,
) -> Option<Result<Value, CodexAppServerError>> {
    // A message with a method is the server's own request or notification, whatever its ID.
    if response.get("method").is_some()
        || response.get("id").and_then(Value::as_u64) != Some(request_id)
    {
        return None;
    }
    if let Some(error) = response.get("error") {
        return Some(Err(protocol_error(operation, error)));
    }
    Some(
        response
            .get("result")
            .cloned()
            .ok_or_else(|| CodexAppServerError::MalformedResponse {
                operation,
                message: "matching response has no result".to_string(),
            }),
    )
}

fn fail_started_process(process: &mut AppServerProcess, message: String) -> AppServerStartFailure {
    AppServerStartFailure {
        primary: CodexAppServerError::ProcessStart { message },
        shutdown: process.stop().err(),
    }
}

fn terminate_and_reap(child: &mut Child) -> Result<(), CodexAppServerError> {
    let termination_error = child.kill().err().map(|error| error.to_string());
    let deadline = Instant::now() + SHUTDOWN_TIMEOUT;
    loop {
        match child.try_wait() {
            Ok(Some(_)) => return Ok(()),
            Ok(None) if Instant::now() < deadline => {
                thread::sleep(SHUTDOWN_POLL_INTERVAL);
            }
            Ok(None) => {
                return Err(CodexAppServerError::Shutdown {
                    message: shutdown_timeout_message(termination_error),
                });
            }
            Err(error) => {
                return Err(CodexAppServerError::Shutdown {
                    message: error.to_string(),
                });
            }
        }
    }
}

fn shutdown_timeout_message(termination_error: Option<String>) -> String {
    let seconds = SHUTDOWN_TIMEOUT.as_secs();
    termination_error.map_or_else(
        || format!("process did not exit within {seconds} seconds"),
        |error| {
            format!(
                "process termination failed ({error}) and it did not exit within {seconds} seconds"
            )
        },
    )
}

fn protocol_error(operation: CodexAppServerOperation, error: &Value) -> CodexAppServerError {
    let code = error
        .get("code")
        .and_then(Value::as_i64)
        .map_or_else(|| "unknown".to_string(), |code| code.to_string());
    let message = error
        .get("message")
        .and_then(Value::as_str)
        .map_or_else(|| error.to_string(), ToString::to_string);
    CodexAppServerError::Protocol {
        operation,
        message: format!("server returned code {code}: {message}"),
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::{
        process::Stdio,
        sync::mpsc,
        time::{Duration, Instant},
    };

    use anyhow::Result;

    use super::{super::AppServerFixture, AppServerClient, AppServerLimits};

    #[test]
    fn shutdown_reaps_the_child_and_bounds_a_stalled_io_worker() -> Result<()> {
        let fixture = AppServerFixture::successful()?;
        let mut client =
            AppServerClient::start(fixture.binary.as_os_str(), AppServerLimits::default())
                .map_err(|failure| failure.primary)?;
        client.initialize()?;
        let process_id = fixture.process_id()?;
        let (release, released) = mpsc::channel();
        let (entered, started) = mpsc::channel();
        let (finished, joined) = mpsc::channel();
        client
            .process
            .runtime
            .as_ref()
            .unwrap()
            .spawn_blocking(move || {
                entered.send(()).unwrap();
                let _ = released.recv_timeout(Duration::from_secs(5));
                finished.send(()).unwrap();
            });
        started.recv_timeout(Duration::from_secs(2))?;
        let started = Instant::now();
        let stopped = client.shutdown();
        let elapsed = started.elapsed();
        let _ = release.send(());
        joined.recv_timeout(Duration::from_secs(2))?;
        stopped.shutdown?;
        assert!(
            elapsed < Duration::from_secs(4),
            "shutdown took {elapsed:?}"
        );
        let alive = std::process::Command::new("kill")
            .args(["-0", &process_id])
            .stderr(Stdio::null())
            .status()?
            .success();
        assert!(!alive, "the app-server outlived bounded I/O cleanup");
        Ok(())
    }
}
