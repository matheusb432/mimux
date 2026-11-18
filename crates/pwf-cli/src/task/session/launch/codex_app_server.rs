//! Creates and names one Codex thread through the app-server protocol.

mod client;

use std::{fmt, marker::PhantomData, path::Path, time::Duration};

pub(super) use client::AppServerLimits;
use client::{AppServerClient, StoppedAppServer};
use pwf_models::session::SessionEffort;
use serde_json::{Value, json};
use thiserror::Error;

#[derive(Debug, Clone, Copy)]
pub(in crate::task::session) enum CodexAppServerOperation {
    ProcessStart,
    Initialize,
    ThreadStart,
    ThreadNameSet,
    ThreadDelete,
    ThreadQueueAdd,
    Shutdown,
}

impl fmt::Display for CodexAppServerOperation {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::ProcessStart => "process start",
            Self::Initialize => "initialize",
            Self::ThreadStart => "thread/start",
            Self::ThreadNameSet => "thread/name/set",
            Self::ThreadDelete => "thread/delete",
            Self::ThreadQueueAdd => "thread/queue/add",
            Self::Shutdown => "shutdown",
        })
    }
}

#[derive(Debug, Error)]
pub(in crate::task::session) enum CodexAppServerError {
    #[error("{operation} failed: {message}", operation = CodexAppServerOperation::ProcessStart)]
    ProcessStart { message: String },
    #[error("{operation} failed: {message}")]
    Transport {
        operation: CodexAppServerOperation,
        message: String,
    },
    #[error("{operation} timed out after {} seconds", waited.as_secs())]
    Timeout {
        operation: CodexAppServerOperation,
        waited: Duration,
    },
    #[error("{operation} returned a malformed response: {message}")]
    MalformedResponse {
        operation: CodexAppServerOperation,
        message: String,
    },
    #[error("{operation} failed: {message}")]
    Protocol {
        operation: CodexAppServerOperation,
        message: String,
    },
    #[error("{operation} failed: {message}", operation = CodexAppServerOperation::Shutdown)]
    Shutdown { message: String },
}

#[derive(Debug)]
struct CodexThreadId(String);

#[derive(Debug)]
struct Unnamed;

#[derive(Debug)]
struct Named;

#[derive(Debug)]
struct OwnedCodexThread<State> {
    id: CodexThreadId,
    state: PhantomData<State>,
}

/// A thread ready to resume. A slow app-server shutdown does not undo the thread it already named.
#[derive(Debug)]
pub(super) struct NamedCodexThread {
    id: CodexThreadId,
    shutdown_failure: Option<CodexAppServerError>,
}

impl NamedCodexThread {
    pub(super) fn id(&self) -> &str {
        &self.id.0
    }

    pub(super) fn shutdown_failure(&self) -> Option<&CodexAppServerError> {
        self.shutdown_failure.as_ref()
    }
}

#[derive(Debug)]
enum PreparationFailure {
    Primary {
        primary: CodexAppServerError,
        shutdown: Option<CodexAppServerError>,
    },
    NamingAndCleanup {
        thread_id: String,
        naming: CodexAppServerError,
        cleanup: CodexAppServerError,
        shutdown: Option<CodexAppServerError>,
    },
}

/// Reports a failure before Codex dispatch begins.
#[derive(Debug)]
pub(in crate::task::session) struct CodexThreadPreparationError {
    title: String,
    failure: Box<PreparationFailure>,
    /// The end of what the app-server wrote to stderr, which often names the real cause.
    stderr_tail: Option<String>,
}

impl fmt::Display for CodexThreadPreparationError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.failure.as_ref() {
            PreparationFailure::Primary { shutdown, .. } => {
                write!(
                    formatter,
                    "Codex app-server could not prepare thread '{}'",
                    self.title
                )?;
                write_shutdown_diagnostic(formatter, shutdown.as_ref())?;
            }
            PreparationFailure::NamingAndCleanup {
                thread_id,
                cleanup,
                shutdown,
                ..
            } => {
                write!(
                    formatter,
                    "Codex app-server could not name thread '{}', and cleanup of unnamed thread '{thread_id}' failed too, so inspect that orphaned thread ({cleanup})",
                    self.title
                )?;
                write_shutdown_diagnostic(formatter, shutdown.as_ref())?;
            }
        }
        if let Some(stderr_tail) = &self.stderr_tail {
            write!(formatter, "; its stderr ended with: {stderr_tail}")?;
        }
        Ok(())
    }
}

impl std::error::Error for CodexThreadPreparationError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self.failure.as_ref() {
            PreparationFailure::Primary { primary, .. } => Some(primary),
            PreparationFailure::NamingAndCleanup { naming, .. } => Some(naming),
        }
    }
}

fn write_shutdown_diagnostic(
    formatter: &mut fmt::Formatter<'_>,
    shutdown: Option<&CodexAppServerError>,
) -> fmt::Result {
    if let Some(shutdown) = shutdown {
        write!(formatter, "; app-server {shutdown}")?;
    }
    Ok(())
}

pub(super) struct ThreadRequest<'request> {
    pub(super) program: &'request std::ffi::OsStr,
    pub(super) title: &'request str,
    pub(super) working_directory: &'request Path,
    pub(super) model: Option<&'request str>,
    pub(super) effort: SessionEffort,
}

pub(super) fn start_and_name_thread(
    request: &ThreadRequest<'_>,
    limits: AppServerLimits,
) -> Result<NamedCodexThread, CodexThreadPreparationError> {
    let mut client = AppServerClient::start(request.program, limits).map_err(|failure| {
        CodexThreadPreparationError {
            title: request.title.to_string(),
            failure: Box::new(PreparationFailure::Primary {
                primary: failure.primary,
                shutdown: failure.shutdown,
            }),
            stderr_tail: None,
        }
    })?;
    let preparation = prepare_thread(&mut client, request);
    conclude_preparation(request.title, preparation, client.shutdown())
}

/// Keeps a thread that was named successfully, however its app-server stopped.
fn conclude_preparation(
    title: &str,
    preparation: Result<OwnedCodexThread<Named>, PreparationFailure>,
    stopped: StoppedAppServer,
) -> Result<NamedCodexThread, CodexThreadPreparationError> {
    match preparation {
        Ok(named) => Ok(NamedCodexThread {
            id: named.id,
            shutdown_failure: stopped.shutdown.err(),
        }),
        Err(failure) => {
            let stderr_tail = stopped.stderr_tail();
            Err(CodexThreadPreparationError {
                title: title.to_string(),
                failure: Box::new(failure.with_shutdown(stopped.shutdown.err())),
                stderr_tail,
            })
        }
    }
}

fn prepare_thread(
    client: &mut AppServerClient,
    request: &ThreadRequest<'_>,
) -> Result<OwnedCodexThread<Named>, PreparationFailure> {
    client.initialize().map_err(PreparationFailure::primary)?;
    let unnamed = start_thread(client, request).map_err(PreparationFailure::primary)?;
    match name_thread(client, unnamed, request.title) {
        Ok(named) => Ok(named),
        Err((unnamed, naming)) => match delete_thread(client, unnamed) {
            Ok(()) => Err(PreparationFailure::primary(naming)),
            Err(cleanup_failure) => Err(PreparationFailure::NamingAndCleanup {
                thread_id: cleanup_failure.thread_id,
                naming,
                cleanup: cleanup_failure.error,
                shutdown: None,
            }),
        },
    }
}

impl PreparationFailure {
    fn primary(primary: CodexAppServerError) -> Self {
        Self::Primary {
            primary,
            shutdown: None,
        }
    }

    fn with_shutdown(self, shutdown: Option<CodexAppServerError>) -> Self {
        match self {
            Self::Primary { primary, .. } => Self::Primary { primary, shutdown },
            Self::NamingAndCleanup {
                thread_id,
                naming,
                cleanup,
                ..
            } => Self::NamingAndCleanup {
                thread_id,
                naming,
                cleanup,
                shutdown,
            },
        }
    }
}

fn start_thread(
    client: &mut AppServerClient,
    request: &ThreadRequest<'_>,
) -> Result<OwnedCodexThread<Unnamed>, CodexAppServerError> {
    let result = client.request(
        CodexAppServerOperation::ThreadStart,
        "thread/start",
        &json!({
            "cwd": request.working_directory,
            "model": request.model,
            "historyMode": "legacy",
            "config": {
                "model_reasoning_effort": request.effort.to_string(),
                "features": {
                    "hooks": false
                }
            }
        }),
    )?;
    OwnedCodexThread::from_thread_start_response(&result)
}

impl OwnedCodexThread<Unnamed> {
    fn from_thread_start_response(result: &Value) -> Result<Self, CodexAppServerError> {
        let id = result
            .get("thread")
            .and_then(|thread| thread.get("id"))
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty())
            .ok_or_else(|| CodexAppServerError::MalformedResponse {
                operation: CodexAppServerOperation::ThreadStart,
                message: "result.thread.id is missing or empty".to_string(),
            })?;
        Ok(Self {
            id: CodexThreadId(id.to_string()),
            state: PhantomData,
        })
    }
}

fn name_thread(
    client: &mut AppServerClient,
    thread: OwnedCodexThread<Unnamed>,
    title: &str,
) -> Result<OwnedCodexThread<Named>, (OwnedCodexThread<Unnamed>, CodexAppServerError)> {
    let result = client.request(
        CodexAppServerOperation::ThreadNameSet,
        "thread/name/set",
        &json!({
            "threadId": &thread.id.0,
            "name": title
        }),
    );
    match result {
        Ok(_) => Ok(OwnedCodexThread {
            id: thread.id,
            state: PhantomData,
        }),
        Err(error) => Err((thread, error)),
    }
}

struct CleanupFailure {
    thread_id: String,
    error: CodexAppServerError,
}

fn delete_thread(
    client: &mut AppServerClient,
    thread: OwnedCodexThread<Unnamed>,
) -> Result<(), CleanupFailure> {
    let thread_id = thread.id.0;
    client
        .request(
            CodexAppServerOperation::ThreadDelete,
            "thread/delete",
            &json!({ "threadId": &thread_id }),
        )
        .map(|_| ())
        .map_err(|error| CleanupFailure { thread_id, error })
}

/// Why the session prompt is not queued on its thread.
#[derive(Debug, Error)]
pub(in crate::task::session) enum PromptQueueError {
    /// Nothing was queued, so the prompt can still reach the agent another way.
    #[error("Codex app-server did not queue the session prompt{}", stderr_note(.stderr_tail.as_deref()))]
    NotQueued {
        #[source]
        cause: CodexAppServerError,
        stderr_tail: Option<String>,
    },
    /// The app-server failed after the request left, so the prompt may wait on the thread.
    #[error(
        "Codex app-server did not confirm queueing the session prompt on thread '{thread_id}'{}",
        stderr_note(.stderr_tail.as_deref())
    )]
    Unconfirmed {
        thread_id: String,
        #[source]
        cause: CodexAppServerError,
        stderr_tail: Option<String>,
    },
}

fn stderr_note(stderr_tail: Option<&str>) -> String {
    stderr_tail.map_or_else(String::new, |tail| {
        format!("; its stderr ended with: {tail}")
    })
}

/// Queues `prompt` as the thread's first message, which `codex resume` starts as its first turn.
/// It needs an app-server of its own: the one that started the thread keeps it loaded and would
/// run the turn itself, then abort it when it stops.
pub(super) fn queue_first_message(
    program: &std::ffi::OsStr,
    thread_id: &str,
    prompt: &str,
    limits: AppServerLimits,
) -> Result<(), PromptQueueError> {
    let mut client =
        AppServerClient::start(program, limits).map_err(|failure| PromptQueueError::NotQueued {
            cause: failure.primary,
            stderr_tail: None,
        })?;
    let queued = request_queue_add(&mut client, thread_id, prompt);
    let stopped = client.shutdown();
    match queued {
        Ok(()) => Ok(()),
        Err(QueueAddFailure::Rejected(cause)) => Err(PromptQueueError::NotQueued {
            cause,
            stderr_tail: stopped.stderr_tail(),
        }),
        Err(QueueAddFailure::Unanswered(cause)) => Err(PromptQueueError::Unconfirmed {
            thread_id: thread_id.to_string(),
            cause,
            stderr_tail: stopped.stderr_tail(),
        }),
    }
}

enum QueueAddFailure {
    /// The request never left, or the app-server answered it with an error.
    Rejected(CodexAppServerError),
    Unanswered(CodexAppServerError),
}

fn request_queue_add(
    client: &mut AppServerClient,
    thread_id: &str,
    prompt: &str,
) -> Result<(), QueueAddFailure> {
    client.initialize().map_err(QueueAddFailure::Rejected)?;
    client
        .request(
            CodexAppServerOperation::ThreadQueueAdd,
            "thread/queue/add",
            &json!({
                "threadId": thread_id,
                "clientUserMessageId": uuid::Uuid::new_v4().to_string(),
                "input": [{
                    "type": "text",
                    "text": prompt,
                    "text_elements": []
                }]
            }),
        )
        .map(|_| ())
        .map_err(|error| match error {
            CodexAppServerError::Protocol { .. } => QueueAddFailure::Rejected(error),
            _ => QueueAddFailure::Unanswered(error),
        })
}

#[cfg(all(test, unix))]
pub(super) mod test_fixture {
    use std::{fs, os::unix::fs::symlink, path::PathBuf};

    use anyhow::Result;
    use serde_json::Value;
    use tempfile::TempDir;

    pub(crate) const OWNED_THREAD_ID: &str = "thr-owned-by-this-request";

    pub(crate) struct AppServerFixture {
        directory: TempDir,
        pub(crate) binary: PathBuf,
        pub(crate) log: PathBuf,
    }

    #[derive(Clone, Copy)]
    enum AppServerFixtureMode {
        Successful,
        NamingFailure { cleanup_fails: bool },
        OversizedResponseLine,
        SilentThreadStart,
        DiesWithStderr,
        QueueRejected,
        SilentQueue,
    }

    impl AppServerFixture {
        pub(crate) fn successful() -> Result<Self> {
            Self::new(AppServerFixtureMode::Successful)
        }

        pub(crate) fn naming_failure(cleanup_fails: bool) -> Result<Self> {
            Self::new(AppServerFixtureMode::NamingFailure { cleanup_fails })
        }

        pub(crate) fn oversized_response_line() -> Result<Self> {
            Self::new(AppServerFixtureMode::OversizedResponseLine)
        }

        pub(crate) fn silent_thread_start() -> Result<Self> {
            Self::new(AppServerFixtureMode::SilentThreadStart)
        }

        pub(crate) fn dies_with_stderr() -> Result<Self> {
            Self::new(AppServerFixtureMode::DiesWithStderr)
        }

        pub(crate) fn queue_rejected() -> Result<Self> {
            Self::new(AppServerFixtureMode::QueueRejected)
        }

        pub(crate) fn silent_queue() -> Result<Self> {
            Self::new(AppServerFixtureMode::SilentQueue)
        }

        fn new(mode: AppServerFixtureMode) -> Result<Self> {
            let directory = tempfile::tempdir()?;
            let binary = directory.path().join("codex");
            let log = directory.path().join("requests.jsonl");
            symlink(
                PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                    .join("src/task/session/launch/codex_app_server/app_server_stub.sh"),
                &binary,
            )?;
            configure_fixture(directory.path(), mode)?;
            Ok(Self {
                directory,
                binary,
                log,
            })
        }

        pub(crate) fn requests(&self) -> Result<Vec<Value>> {
            Ok(fs::read_to_string(&self.log)?
                .lines()
                .map(serde_json::from_str)
                .collect::<serde_json::Result<Vec<_>>>()?)
        }

        /// The process ID the stub recorded when it started.
        pub(crate) fn process_id(&self) -> Result<String> {
            Ok(fs::read_to_string(self.directory.path().join("pid"))?
                .trim()
                .to_string())
        }
    }

    fn configure_fixture(path: &std::path::Path, mode: AppServerFixtureMode) -> Result<()> {
        match mode {
            AppServerFixtureMode::Successful => Ok(()),
            AppServerFixtureMode::NamingFailure { cleanup_fails } => {
                fs::write(path.join("naming-fails"), "")?;
                write_cleanup_failure_marker(path, cleanup_fails)
            }
            AppServerFixtureMode::OversizedResponseLine => {
                fs::write(path.join("oversized-response-line"), "")?;
                Ok(())
            }
            AppServerFixtureMode::SilentThreadStart => {
                fs::write(path.join("silent-thread-start"), "")?;
                Ok(())
            }
            AppServerFixtureMode::DiesWithStderr => {
                fs::write(path.join("dies-with-stderr"), "")?;
                Ok(())
            }
            AppServerFixtureMode::QueueRejected => {
                fs::write(path.join("queue-rejected"), "")?;
                Ok(())
            }
            AppServerFixtureMode::SilentQueue => {
                fs::write(path.join("silent-queue"), "")?;
                Ok(())
            }
        }
    }

    fn write_cleanup_failure_marker(path: &std::path::Path, enabled: bool) -> Result<()> {
        if enabled {
            fs::write(path.join("cleanup-fails"), "")?;
        }
        Ok(())
    }
}

#[cfg(all(test, unix))]
pub(super) use test_fixture::{AppServerFixture, OWNED_THREAD_ID};

#[cfg(test)]
#[cfg(unix)]
mod tests {
    use std::{
        path::{Path, PathBuf},
        time::Duration,
    };

    use anyhow::{Result, bail};
    use pwf_models::session::SessionEffort;
    use serde_json::{Value, json};

    use super::{
        AppServerClient, AppServerLimits, CodexAppServerError, OWNED_THREAD_ID, OwnedCodexThread,
        PhantomData, StoppedAppServer, ThreadRequest, conclude_preparation, start_and_name_thread,
        test_fixture::AppServerFixture,
    };

    const TITLE: &str = "FOO-0001 - sample task";

    fn start(
        binary: &Path,
        model: Option<&str>,
        effort: SessionEffort,
        limits: AppServerLimits,
    ) -> Result<super::NamedCodexThread, super::CodexThreadPreparationError> {
        start_and_name_thread(
            &ThreadRequest {
                program: binary.as_os_str(),
                title: TITLE,
                working_directory: &PathBuf::from("/projects/foo"),
                model,
                effort,
            },
            limits,
        )
    }

    /// Renders the error as the CLI does, with every source after its context.
    fn diagnostic(error: super::CodexThreadPreparationError) -> String {
        format!("{:#}", anyhow::Error::new(error))
    }

    #[test]
    fn naming_failure_deletes_only_thread_id_returned_by_start() -> Result<()> {
        let fixture = AppServerFixture::naming_failure(false)?;

        let Err(error) = start(
            &fixture.binary,
            Some("gpt-5.6"),
            SessionEffort::Max,
            AppServerLimits::default(),
        ) else {
            bail!("thread naming should fail");
        };

        let requests = fixture.requests()?;
        assert_eq!(
            requests
                .iter()
                .filter_map(|request| request["method"].as_str())
                .collect::<Vec<_>>(),
            [
                "initialize",
                "initialized",
                "thread/start",
                "thread/name/set",
                "thread/delete",
            ]
        );
        assert_eq!(
            requests[2]["params"],
            json!({
                "cwd": "/projects/foo",
                "model": "gpt-5.6",
                "historyMode": "legacy",
                "config": {
                    "model_reasoning_effort": "max",
                    "features": {
                        "hooks": false
                    }
                }
            })
        );
        assert_eq!(requests[3]["params"]["threadId"], OWNED_THREAD_ID);
        assert_eq!(requests[4]["params"]["threadId"], OWNED_THREAD_ID);
        let transcript = requests
            .iter()
            .map(Value::to_string)
            .collect::<Vec<_>>()
            .join("\n");
        assert!(!transcript.contains("thr-existing-before"));
        assert!(!transcript.contains("thr-created-concurrently"));
        assert!(!transcript.contains("turn/start"));

        let diagnostic = diagnostic(error);
        assert!(diagnostic.contains("thread/name/set"), "{diagnostic}");
        assert!(diagnostic.contains(TITLE), "{diagnostic}");
        Ok(())
    }

    #[test]
    fn cleanup_failure_retains_both_errors_and_exact_orphan_id() -> Result<()> {
        let fixture = AppServerFixture::naming_failure(true)?;

        let Err(error) = start(
            &fixture.binary,
            None,
            SessionEffort::High,
            AppServerLimits::default(),
        ) else {
            bail!("thread naming and cleanup should fail");
        };

        let requests = fixture.requests()?;
        assert_eq!(requests[2]["params"]["model"], Value::Null);
        let diagnostic = diagnostic(error);
        assert!(
            diagnostic.contains("name denied by fixture"),
            "{diagnostic}"
        );
        assert!(
            diagnostic.contains("delete denied by fixture"),
            "{diagnostic}"
        );
        assert!(diagnostic.contains(OWNED_THREAD_ID), "{diagnostic}");
        assert!(diagnostic.contains(TITLE), "{diagnostic}");
        Ok(())
    }

    #[test]
    fn oversized_response_line_is_rejected_at_the_reader_boundary() -> Result<()> {
        let fixture = AppServerFixture::oversized_response_line()?;

        let Err(error) = start(
            &fixture.binary,
            None,
            SessionEffort::High,
            AppServerLimits::default(),
        ) else {
            bail!("oversized response line should fail");
        };

        let diagnostic = diagnostic(error);
        assert!(
            diagnostic.contains(
                "initialize returned a malformed response: response line exceeds 1048576-byte limit"
            ),
            "{diagnostic}"
        );
        let requests = fixture.requests()?;
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0]["method"], "initialize");
        assert!(!requests[0].to_string().contains("turn/start"));
        Ok(())
    }

    #[test]
    fn a_silent_request_times_out_and_names_its_operation() -> Result<()> {
        let fixture = AppServerFixture::silent_thread_start()?;

        let Err(error) = start(
            &fixture.binary,
            None,
            SessionEffort::High,
            AppServerLimits {
                request: Duration::from_millis(200),
                preparation: Duration::from_secs(30),
            },
        ) else {
            bail!("a silent thread/start should time out");
        };

        let diagnostic = diagnostic(error);
        assert!(
            diagnostic.contains("thread/start timed out"),
            "{diagnostic}"
        );
        Ok(())
    }

    #[test]
    fn an_unread_request_pipe_reaches_the_preparation_deadline_and_reaps_the_child() -> Result<()> {
        let fixture = AppServerFixture::successful()?;
        std::fs::write(fixture.binary.parent().unwrap().join("unread-stdin"), "")?;
        let model = "m".repeat(1024 * 1024);
        assert!(model.parse::<pwf_models::session::AgentModel>().is_ok());
        for limits in [
            AppServerLimits {
                request: Duration::from_secs(30),
                preparation: Duration::from_millis(300),
            },
            AppServerLimits {
                request: Duration::from_millis(200),
                preparation: Duration::from_secs(30),
            },
        ] {
            let started = std::time::Instant::now();
            let error =
                start(&fixture.binary, Some(&model), SessionEffort::High, limits).unwrap_err();
            assert!(started.elapsed() < Duration::from_secs(5));
            let diagnostic = diagnostic(error);
            assert!(
                diagnostic.contains("thread/start timed out"),
                "{diagnostic}"
            );
            let alive = std::process::Command::new("kill")
                .args(["-0", &fixture.process_id()?])
                .stderr(std::process::Stdio::null())
                .status()?
                .success();
            assert!(!alive, "the app-server outlived the write timeout");
        }
        Ok(())
    }

    #[test]
    fn the_preparation_deadline_shortens_a_request_that_would_outlive_it() -> Result<()> {
        let fixture = AppServerFixture::silent_thread_start()?;
        let started = std::time::Instant::now();

        let Err(error) = start(
            &fixture.binary,
            None,
            SessionEffort::High,
            AppServerLimits {
                request: Duration::from_secs(30),
                preparation: Duration::from_millis(300),
            },
        ) else {
            bail!("a silent thread/start should reach the preparation deadline");
        };

        assert!(started.elapsed() < Duration::from_secs(10));
        let diagnostic = diagnostic(error);
        assert!(
            diagnostic.contains("thread/start timed out"),
            "{diagnostic}"
        );
        Ok(())
    }

    #[test]
    fn a_server_request_sharing_a_request_id_is_not_taken_for_its_response() -> Result<()> {
        let fixture = AppServerFixture::successful()?;

        let thread = start(
            &fixture.binary,
            None,
            SessionEffort::High,
            AppServerLimits::default(),
        )?;

        assert_eq!(thread.id(), OWNED_THREAD_ID);
        Ok(())
    }

    #[test]
    fn a_dead_app_server_reports_the_end_of_its_stderr() -> Result<()> {
        let fixture = AppServerFixture::dies_with_stderr()?;

        let Err(error) = start(
            &fixture.binary,
            None,
            SessionEffort::High,
            AppServerLimits::default(),
        ) else {
            bail!("a dead app-server should fail the preparation");
        };

        let diagnostic = diagnostic(error);
        assert!(diagnostic.contains("not logged in"), "{diagnostic}");
        assert!(diagnostic.contains("closed stdout"), "{diagnostic}");
        Ok(())
    }

    #[test]
    fn a_failed_shutdown_keeps_the_thread_that_was_already_named() {
        let named = OwnedCodexThread {
            id: super::CodexThreadId(OWNED_THREAD_ID.to_string()),
            state: PhantomData,
        };
        let stopped = StoppedAppServer::for_test(Err(CodexAppServerError::Shutdown {
            message: "process did not exit".to_string(),
        }));

        let thread = conclude_preparation(TITLE, Ok(named), stopped).unwrap();

        assert_eq!(thread.id(), OWNED_THREAD_ID);
        let failure = thread.shutdown_failure().unwrap().to_string();
        assert!(failure.contains("process did not exit"), "{failure}");
    }

    #[test]
    fn dropping_the_client_kills_and_reaps_its_process() -> Result<()> {
        let fixture = AppServerFixture::successful()?;
        let mut client =
            AppServerClient::start(fixture.binary.as_os_str(), AppServerLimits::default())
                .map_err(|failure| failure.primary)?;
        client.initialize()?;
        let process_id = fixture.process_id()?;

        drop(client);

        let alive = std::process::Command::new("kill")
            .args(["-0", &process_id])
            .stderr(std::process::Stdio::null())
            .status()?
            .success();
        assert!(!alive, "the app-server outlived its client");
        Ok(())
    }

    #[test]
    fn timeout_messages_report_the_time_they_waited() {
        let error = CodexAppServerError::Timeout {
            operation: super::CodexAppServerOperation::Initialize,
            waited: Duration::from_secs(7),
        };

        assert_eq!(error.to_string(), "initialize timed out after 7 seconds");
    }
}
