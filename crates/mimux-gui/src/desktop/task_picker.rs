//! The task picker's requests the desktop answers. Reading pwf's tasks and session options,
//! adding and drafting a task, and typing a `pwf session` command run off the desktop's loop,
//! since pwf and a new session's shell take a while; a new session's tab then opens on the loop,
//! which owns the tabs, once a [`StartedTaskSession`] comes back to it. Every fetch, add, and
//! dispatch is answered, after a failure or a timeout too: an unanswered fetch would leave the
//! picker loading, and an unanswered add or dispatch would hold back the next. Drafts wait until
//! the text stops changing and run one at a time, so typing does not start a pwf per key.

use std::time::Duration;

use mimux_application::ghostty::{
    open_available_desktop_session, open_desktop_session::OpenDesktopSession,
};
use mimux_client::RpcError;
use mimux_models::{HostSession, SessionName, terminal::TerminalCommandLine};
use mimux_wire::pb::ErrorReason;
use tokio::{
    sync::{mpsc, watch},
    task::JoinHandle,
};
use tonic::Code;

use super::{
    DesktopTask, WindowRequests,
    client::{CommandSession, CommandShell, RpcDesktopClient, TaskTrackerRequestError},
    renderer::ShellRenderer,
};
use crate::window_shell::{
    ShellCommand,
    task_picker::{
        TaskPickerAdd, TaskPickerAddFailure, TaskPickerDispatch, TaskPickerDispatchId,
        TaskPickerDispatchOutcome, TaskPickerDraftRequest, TaskPickerFetchId, TaskPickerFetched,
        TaskPickerReply, TaskPickerRequest, TaskPickerState, TaskPickerTarget,
    },
};

/// Bounds reading tasks, options, and drafts, beyond the server's own bound on pwf.
const TASK_PICKER_FETCH_DURATION_MAX: Duration = Duration::from_secs(30);
/// Bounds adding a task, beyond the server's own bound on pwf.
const TASK_PICKER_ADD_DURATION_MAX: Duration = Duration::from_secs(30);
/// How long the search text stays the same before pwf drafts it: a pause in typing.
const TASK_PICKER_DRAFT_QUIET_DURATION: Duration = Duration::from_millis(250);
/// Bounds typing a command, beyond the server's wait for a new session's shell.
const TASK_PICKER_DISPATCH_DURATION_MAX: Duration = Duration::from_secs(30);
const SERVER_OUTDATED: &str =
    "Mimux's server is older than this window and does not know this request; restart the server";
const SERVER_SILENT: &str = "Mimux's server did not answer";

/// A new session a dispatch typed its command into, whose tab the desktop's loop opens.
pub(super) struct StartedTaskSession {
    id: TaskPickerDispatchId,
    session: SessionName,
    insert_after: Option<HostSession>,
    show: bool,
}

/// Where the window's draft requests go, and the task that drafts them.
pub(super) struct TaskDrafts {
    pub requests: watch::Sender<Option<TaskPickerDraftRequest>>,
    pub drafting: JoinHandle<()>,
}

impl TaskDrafts {
    /// Starts drafting for one window, whose answers go to `commands`.
    pub(super) fn start(client: RpcDesktopClient, commands: mpsc::Sender<ShellCommand>) -> Self {
        let (requests, received) = watch::channel(None);
        Self {
            requests,
            drafting: tokio::spawn(draft(client, received, commands)),
        }
    }
}

impl DesktopTask {
    /// Reads tasks and options, adds a task, or runs a command in the background, hands a draft
    /// to the window's drafting, or keeps what the picker remembers; a failed save is logged and
    /// the picker carries on.
    pub(super) fn answer_task_picker(&self, request: TaskPickerRequest, window: &WindowRequests) {
        match request {
            TaskPickerRequest::Fetch(id) => {
                tokio::spawn(fetch(self.client.clone(), id, window.commands.clone()));
            }
            TaskPickerRequest::Add(add) => {
                tokio::spawn(add_task(self.client.clone(), add, window.commands.clone()));
            }
            TaskPickerRequest::Draft(request) => {
                window.task_drafts.requests.send_replace(Some(request));
            }
            TaskPickerRequest::Dispatch(dispatch) => {
                tokio::spawn(run_dispatch(
                    self.client.clone(),
                    dispatch,
                    window.commands.clone(),
                    window.task_sessions.clone(),
                ));
            }
            TaskPickerRequest::Save(state) => {
                if let Err(error) = self.task_picker_state.save(&state) {
                    tracing::warn!(
                        error = format!("{error:#}"),
                        "the task picker's options were not saved"
                    );
                }
            }
        }
    }

    /// What the task picker remembered at the last launch; nothing when that cannot be read.
    pub(super) fn remembered_task_picker(&self) -> TaskPickerState {
        self.task_picker_state.load().unwrap_or_else(|error| {
            tracing::warn!(
                error = format!("{error:#}"),
                "the task picker's remembered options were not read"
            );
            TaskPickerState::default()
        })
    }

    /// Opens the tab of a session a dispatch started, adding its project to the profile when
    /// needed, as the palette does, then tells the picker the dispatch started.
    pub(super) async fn open_task_session(
        &mut self,
        started: StartedTaskSession,
        renderer: &ShellRenderer,
    ) {
        let StartedTaskSession {
            id,
            session,
            insert_after,
            show,
        } = started;
        let opened = super::opened_in_profile(
            open_available_desktop_session::execute(
                OpenDesktopSession {
                    session: HostSession::local(session.clone()),
                    insert_after,
                    show,
                },
                &mut self.desktop,
                &self.client,
                renderer,
            )
            .await,
        );
        let outcome = match opened {
            Ok(()) => TaskPickerDispatchOutcome::Started,
            Err(error) => TaskPickerDispatchOutcome::StartedWithoutTab {
                session,
                reason: format!("{error:#}"),
            },
        };
        renderer
            .notify(ShellCommand::TaskPicker(TaskPickerReply::Dispatched {
                id,
                outcome,
            }))
            .await;
    }
}

/// Reads the tasks and the options together and answers with each one's own result.
async fn fetch(
    client: RpcDesktopClient,
    id: TaskPickerFetchId,
    commands: mpsc::Sender<ShellCommand>,
) {
    let (tasks, options) = tokio::join!(
        bounded_read(client.tracked_tasks()),
        bounded_read(client.task_session_options()),
    );
    let fetched = TaskPickerFetched { id, tasks, options };
    let _ = commands
        .send(ShellCommand::TaskPicker(TaskPickerReply::Fetched(fetched)))
        .await;
}

/// Adds the task and answers with it, or with why pwf did not or may not have added it.
async fn add_task(
    client: RpcDesktopClient,
    add: TaskPickerAdd,
    commands: mpsc::Sender<ShellCommand>,
) {
    let TaskPickerAdd {
        id,
        project,
        shorthand,
        request_id,
    } = add;
    let added = tokio::time::timeout(
        TASK_PICKER_ADD_DURATION_MAX,
        client.add_tracked_task(&project, &shorthand, &request_id),
    )
    .await;
    let outcome = match added {
        Ok(Ok(task)) => Ok(task),
        Ok(Err(error)) => Err(add_failure(&error)),
        // The server may still add it.
        Err(_) => Err(TaskPickerAddFailure::Unconfirmed(format!(
            "{SERVER_SILENT} in time"
        ))),
    };
    let _ = commands
        .send(ShellCommand::TaskPicker(TaskPickerReply::Added {
            id,
            outcome,
        }))
        .await;
}

/// Drafts the latest request once requests stop changing for
/// [`TASK_PICKER_DRAFT_QUIET_DURATION`], one draft at a time, and answers each draft it read.
/// Ends with the window, which drops the requests' sender.
async fn draft(
    client: RpcDesktopClient,
    mut requests: watch::Receiver<Option<TaskPickerDraftRequest>>,
    commands: mpsc::Sender<ShellCommand>,
) {
    while requests.changed().await.is_ok() {
        // Each further change, a key typed, restarts the wait.
        loop {
            match tokio::time::timeout(TASK_PICKER_DRAFT_QUIET_DURATION, requests.changed()).await {
                Ok(Ok(())) => {}
                Ok(Err(_)) => return,
                Err(_) => break,
            }
        }
        let Some(request) = requests.borrow_and_update().clone() else {
            continue;
        };
        let draft =
            bounded_read(client.draft_tracked_task(&request.project, &request.shorthand)).await;
        let drafted = TaskPickerReply::Drafted {
            id: request.id,
            draft,
        };
        if commands
            .send(ShellCommand::TaskPicker(drafted))
            .await
            .is_err()
        {
            return;
        }
    }
}

/// What `reading` read, or why it could not, as the picker says it.
async fn bounded_read<T>(
    reading: impl Future<Output = Result<T, TaskTrackerRequestError>>,
) -> Result<T, String> {
    match tokio::time::timeout(TASK_PICKER_FETCH_DURATION_MAX, reading).await {
        Ok(Ok(read)) => Ok(read),
        Ok(Err(error)) => Err(tracker_failure(&error)),
        Err(_) => Err(format!("{SERVER_SILENT} in time")),
    }
}

/// Types the command, then hands a session it started to the loop, whose tab opening answers the
/// picker, or answers the picker itself.
async fn run_dispatch(
    client: RpcDesktopClient,
    dispatch: TaskPickerDispatch,
    commands: mpsc::Sender<ShellCommand>,
    task_sessions: mpsc::Sender<StartedTaskSession>,
) {
    let TaskPickerDispatch {
        id,
        session,
        target,
    } = dispatch;
    let ran = run_on(&client, &target, session.shell_line()).await;
    let outcome = match (ran, target) {
        (
            Ok(CommandSession {
                session,
                created: true,
            }),
            TaskPickerTarget::ProjectSession {
                show, insert_after, ..
            },
        ) => {
            let started = StartedTaskSession {
                id,
                session,
                insert_after,
                show,
            };
            // The loop answers once the tab opened; it stops only with the window.
            let _ = task_sessions.send(started).await;
            return;
        }
        // The command went into the shown tab's idle session or the current one.
        (Ok(_), _) => TaskPickerDispatchOutcome::Started,
        (Err(outcome), _) => outcome,
    };
    let _ = commands
        .send(ShellCommand::TaskPicker(TaskPickerReply::Dispatched {
            id,
            outcome,
        }))
        .await;
}

/// Types `line` into the shell of `target` on this machine; returns the session it ran in, or
/// how the dispatch ended.
async fn run_on(
    client: &RpcDesktopClient,
    target: &TaskPickerTarget,
    line: String,
) -> Result<CommandSession, TaskPickerDispatchOutcome> {
    let shell = match target {
        TaskPickerTarget::ProjectSession {
            project,
            idle_session,
            ..
        } => CommandShell::ProjectSession {
            project,
            idle_session: idle_session.as_ref(),
        },
        TaskPickerTarget::CurrentSession(current) => {
            if let Some(host) = current.host() {
                return Err(TaskPickerDispatchOutcome::Failed(format!(
                    "{current} runs on {host}, and the picker runs pwf on this machine only"
                )));
            }
            CommandShell::IdleSession(current.name())
        }
    };
    let command = TerminalCommandLine::try_new(line).map_err(|error| {
        TaskPickerDispatchOutcome::Failed(format!("the command cannot be typed: {error}"))
    })?;
    let ran = tokio::time::timeout(
        TASK_PICKER_DISPATCH_DURATION_MAX,
        client.run_command(shell, &command),
    )
    .await;
    match ran {
        Ok(Ok(session)) => Ok(session),
        Ok(Err(error)) if error.reason() == Some(ErrorReason::TerminalSessionBusy) => {
            Err(TaskPickerDispatchOutcome::Busy)
        }
        Ok(Err(error)) => Err(TaskPickerDispatchOutcome::Failed(server_failure(&error))),
        Err(_) => Err(TaskPickerDispatchOutcome::Failed(format!(
            "{SERVER_SILENT} in time"
        ))),
    }
}

/// Why reading what pwf reports failed, as the picker says it after naming what it read.
fn tracker_failure(error: &TaskTrackerRequestError) -> String {
    match error {
        TaskTrackerRequestError::Rpc(error) => {
            tracker_reason_failure(error.reason(), error.message())
                .unwrap_or_else(|| server_failure(error))
        }
        TaskTrackerRequestError::Undecodable(_) => format!(
            "{error}; Mimux's server and this window may be different versions, so restart the \
             server"
        ),
    }
}

/// Why an add failed, and whether pwf may have added the task anyway: only a refusal from pwf or
/// the server before it ran pwf rules that out.
fn add_failure(error: &TaskTrackerRequestError) -> TaskPickerAddFailure {
    let TaskTrackerRequestError::Rpc(rpc) = error else {
        return TaskPickerAddFailure::Unconfirmed(tracker_failure(error));
    };
    let reason = match rpc.reason() {
        // pwf's own reason, without the advice to reopen the picker that a reading gets.
        Some(ErrorReason::TaskTrackerUnreachable | ErrorReason::TaskTrackerFailed) => {
            rpc.message().to_owned()
        }
        _ => tracker_failure(error),
    };
    match rpc.code() {
        Code::FailedPrecondition | Code::InvalidArgument | Code::Unimplemented => {
            TaskPickerAddFailure::NotAdded(reason)
        }
        _ => TaskPickerAddFailure::Unconfirmed(reason),
    }
}

/// What a person can do about a failure the server gave a task tracker reason; `None` for
/// another reason.
fn tracker_reason_failure(reason: Option<ErrorReason>, message: &str) -> Option<String> {
    Some(match reason? {
        ErrorReason::TaskTrackerNotInstalled => {
            "pwf is not installed on this machine; install it, then open the picker again"
                .to_owned()
        }
        ErrorReason::TaskTrackerUnreachable => {
            format!("{message}; start pwf's server, then open the picker again")
        }
        ErrorReason::TaskTrackerFailed => message.to_owned(),
        _ => return None,
    })
}

/// Why a request failed: the server's own message, or that it is outdated or did not answer.
pub(super) fn server_failure(error: &RpcError) -> String {
    server_code_failure(error.code(), error.reason()).map_or_else(
        || {
            if error.message().is_empty() {
                error.to_string()
            } else {
                error.message().to_owned()
            }
        },
        str::to_owned,
    )
}

/// What a status the server gave no reason means to a person; `None` when its message says it.
fn server_code_failure(code: Code, reason: Option<ErrorReason>) -> Option<&'static str> {
    if reason.is_some() {
        return None;
    }
    match code {
        // A server without the RPC is a build older than this window.
        Code::Unimplemented => Some(SERVER_OUTDATED),
        Code::Unavailable | Code::DeadlineExceeded | Code::Cancelled => Some(SERVER_SILENT),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn task_tracker_failures_say_what_to_do_about_pwf() {
        assert_eq!(
            tracker_reason_failure(Some(ErrorReason::TaskTrackerNotInstalled), "ignored")
                .as_deref(),
            Some("pwf is not installed on this machine; install it, then open the picker again")
        );
        assert_eq!(
            tracker_reason_failure(
                Some(ErrorReason::TaskTrackerUnreachable),
                "pwf cannot reach its server: connection refused"
            )
            .as_deref(),
            Some(
                "pwf cannot reach its server: connection refused; start pwf's server, then open \
                 the picker again"
            )
        );
        assert_eq!(
            tracker_reason_failure(
                Some(ErrorReason::TaskTrackerFailed),
                "pwf failed: invalid settings"
            )
            .as_deref(),
            Some("pwf failed: invalid settings")
        );
        assert_eq!(
            tracker_reason_failure(Some(ErrorReason::ProjectNotFound), "no project"),
            None
        );
        assert_eq!(tracker_reason_failure(None, "unexpected"), None);
    }

    #[test]
    fn server_failures_without_a_reason_say_the_server_is_outdated_or_silent() {
        assert_eq!(
            server_code_failure(Code::Unimplemented, None),
            Some(SERVER_OUTDATED)
        );
        for code in [Code::Unavailable, Code::DeadlineExceeded, Code::Cancelled] {
            assert_eq!(server_code_failure(code, None), Some(SERVER_SILENT));
        }
        assert_eq!(
            server_code_failure(Code::FailedPrecondition, Some(ErrorReason::NotDirectory)),
            None,
            "the server's message says why"
        );
        assert_eq!(server_code_failure(Code::Internal, None), None);
    }
}
