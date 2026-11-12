//! pwf tasks, read and added through the installed `pwf` command.

use std::{collections::BTreeMap, sync::Arc, time::Duration};

use anyhow::Context as _;
use mimux_application::ports::{TaskTracker, TaskTrackerError, TrackedTaskSummary};
use mimux_models::{
    ProjectId,
    agents::{AgentHarness, AgentTaskId},
    task_session::{
        AgentAccountName, AgentChoice, AgentModelName, TaskSessionAgent, TaskSessionDefaults,
        TaskSessionModelEffort, TaskSessionOptions, TaskSessionSnippet, TaskSessionSnippetId,
    },
    task_tracker::{
        TrackedTask, TrackedTaskBody, TrackedTaskBoxName, TrackedTaskClaim, TrackedTaskClaimAgent,
        TrackedTaskDraft, TrackedTaskListing, TrackedTaskRequestId, TrackedTaskShorthand,
        TrackedTaskTitle,
    },
};
use serde::Deserialize;

use crate::tmux::activity::{BoundedCommandError, InspectionOutput, run_bounded, run_inspection};

/// Bounds one `pwf` command, which may start pwf's own server.
const PWF_COMMAND_DURATION_MAX: Duration = Duration::from_secs(5);
/// Bounds the active-task listing, which reads every active task; it stays under the deadline
/// `mimux-client` gives a request.
const PWF_LISTING_DURATION_MAX: Duration = Duration::from_secs(10);
/// Bounds the active-task listing's JSON, leaving room to grow several times past the 270 KB that
/// 165 active tasks printed when it was set.
pub const PWF_LISTING_OUTPUT_BYTES_MAX: u64 = 2 * 1024 * 1024;
/// Bounds `pwf session-options --json`, which prints a few hundred bytes.
const PWF_SESSION_OPTIONS_OUTPUT_BYTES_MAX: u64 = 64 * 1024;
/// Bounds the one task `pwf task add --json` prints, leaving room for a body several times the
/// preview bound.
const PWF_TASK_OUTPUT_BYTES_MAX: u64 = 512 * 1024;
/// pwf reports an unknown or malformed task ID with these statuses.
const PWF_TASK_MISSING_EXIT_CODES: [i32; 2] = [1, 2];
/// pwf exits with 69 when it cannot reach its server or the server never answered a read, and
/// with 75 when the server never answered a change, which it may or may not have made.
const PWF_SERVER_UNREACHABLE_EXIT_CODES: [i32; 2] = [69, 75];
/// clap ends pwf's argument errors with a usage block a person reading the reason does not need.
const PWF_USAGE_SEPARATOR: &str = "\n\nUsage:";
/// How pwf's error for a task it added but could not read back starts, after clap's `error: `
/// and before the task's ID, as pwf-cli's `task add` prints it.
const PWF_ADDED_UNREAD_PREFIX: &str = "Added task ";
/// What follows the task's ID in that error.
const PWF_ADDED_UNREAD_INFIX: &str = ", but reading it back failed";
/// clap starts each error pwf prints with this.
const PWF_ERROR_PREFIX: &str = "error: ";
/// Keeps pwf from reading shorthand that starts with `-` as a flag.
const PWF_POSITIONALS_SEPARATOR: &str = "--";
/// Bounds the stderr an error carries, which a gRPC status message relays.
const PWF_FAILURE_REASON_CHARS_MAX: usize = 512;

/// One task as `pwf task get --long=json` prints it.
#[derive(Deserialize)]
struct PwfTask {
    title: String,
    status: String,
}

/// One task as `pwf task list --long=json` lists it and `pwf task add --json` prints it, with the
/// fields mimux shows.
#[derive(Deserialize)]
struct PwfListedTask {
    id: String,
    title: String,
    created: String,
    effort: Option<String>,
    priority: Option<String>,
    blocked_by: Option<Vec<String>>,
    claim: Option<PwfClaim>,
    body: String,
}

#[derive(Deserialize)]
struct PwfClaim {
    agent: String,
    box_name: Option<String>,
}

/// The task `pwf task add --dry-run --json` would add, with the fields a draft shows.
#[derive(Deserialize)]
struct PwfDraft {
    title: String,
    body: String,
}

/// What `pwf session-options --json` prints, with the fields mimux offers.
#[derive(Deserialize)]
struct PwfSessionOptions {
    snippets: Vec<PwfSnippet>,
    agents: Vec<PwfAgent>,
    efforts: Vec<String>,
    defaults: PwfSessionDefaults,
}

#[derive(Deserialize)]
struct PwfSnippet {
    id: String,
    text: Option<String>,
}

#[derive(Deserialize)]
struct PwfAgent {
    id: String,
    accounts: Vec<String>,
}

#[derive(Deserialize)]
struct PwfSessionDefaults {
    agent: String,
    account: Option<String>,
    model: Option<String>,
    effort: String,
    model_efforts: BTreeMap<String, String>,
    effort_fallback: String,
}

/// Reads tasks from the user's pwf.
#[derive(Clone, Debug)]
pub struct PwfTasks {
    executable: Arc<str>,
}

impl Default for PwfTasks {
    fn default() -> Self {
        Self::at("pwf")
    }
}

impl PwfTasks {
    /// Runs `executable`, a path or a program name searched on `PATH`.
    #[must_use]
    pub fn at(executable: impl Into<Arc<str>>) -> Self {
        Self {
            executable: executable.into(),
        }
    }

    async fn task_output(&self, id: &AgentTaskId) -> anyhow::Result<Option<Vec<u8>>> {
        let mut command = tokio::process::Command::new(self.executable.as_ref());
        command.args(["task", "get", id.as_ref(), "--long=json"]);
        let output = run_inspection(command, PWF_COMMAND_DURATION_MAX, |status, _| {
            status
                .code()
                .is_some_and(|code| PWF_TASK_MISSING_EXIT_CODES.contains(&code))
        })
        .await
        .with_context(|| format!("running pwf for task {id}"))?;
        if output.status.success() {
            return Ok(Some(output.stdout));
        }
        if output.failure_expected {
            return Ok(None);
        }
        anyhow::bail!(
            "pwf failed with {} for task {id}: {}",
            output.status,
            String::from_utf8_lossy(&output.stderr).trim()
        )
    }

    /// What pwf printed when run with `arguments` and it succeeded.
    async fn read(
        &self,
        arguments: &[&str],
        duration_max: Duration,
        output_bytes_max: u64,
    ) -> Result<Vec<u8>, TaskTrackerError> {
        let mut command = tokio::process::Command::new(self.executable.as_ref());
        command.args(arguments);
        let output = run_bounded(command, duration_max, output_bytes_max, |_, _| false)
            .await
            .map_err(|error| match error {
                BoundedCommandError::Spawn(source)
                    if source.kind() == std::io::ErrorKind::NotFound =>
                {
                    TaskTrackerError::NotInstalled
                }
                BoundedCommandError::Spawn(source) | BoundedCommandError::Io(source) => {
                    TaskTrackerError::Process(source)
                }
                BoundedCommandError::Timeout => TaskTrackerError::TimedOut { duration_max },
                BoundedCommandError::OutputTooLarge { bytes_max } => {
                    TaskTrackerError::OutputTooLarge { bytes_max }
                }
            })?;
        if output.status.success() {
            return Ok(output.stdout);
        }
        let reason = failure_reason(&output);
        Err(
            if output
                .status
                .code()
                .is_some_and(|code| PWF_SERVER_UNREACHABLE_EXIT_CODES.contains(&code))
            {
                TaskTrackerError::Unreachable { reason }
            } else {
                TaskTrackerError::Failed { reason }
            },
        )
    }
}

impl TaskTracker for PwfTasks {
    async fn task(&self, id: &AgentTaskId) -> anyhow::Result<Option<TrackedTaskSummary>> {
        let Some(stdout) = self.task_output(id).await? else {
            return Ok(None);
        };
        let task: PwfTask = serde_json::from_slice(&stdout)
            .with_context(|| format!("pwf printed an unreadable task {id}"))?;
        Ok(Some(TrackedTaskSummary {
            title: task.title,
            status: task.status,
        }))
    }

    async fn active_tasks(&self) -> Result<TrackedTaskListing, TaskTrackerError> {
        // Without `--all`, pwf narrows the listing to the box's default projects and a page.
        let stdout = self
            .read(
                &["task", "list", "--all", "--status", "active", "--long=json"],
                PWF_LISTING_DURATION_MAX,
                PWF_LISTING_OUTPUT_BYTES_MAX,
            )
            .await?;
        decode_listing(&stdout)
    }

    async fn session_options(&self) -> Result<TaskSessionOptions, TaskTrackerError> {
        let stdout = self
            .read(
                &["session-options", "--json"],
                PWF_COMMAND_DURATION_MAX,
                PWF_SESSION_OPTIONS_OUTPUT_BYTES_MAX,
            )
            .await?;
        decode_session_options(&stdout).map_err(TaskTrackerError::Undecodable)
    }

    async fn add_task(
        &self,
        project: &ProjectId,
        shorthand: &TrackedTaskShorthand,
        request_id: &TrackedTaskRequestId,
    ) -> Result<TrackedTask, TaskTrackerError> {
        let request_id = format!("--request-id={request_id}");
        let stdout = self
            .read(
                &[
                    "task",
                    "add",
                    "--json",
                    &request_id,
                    project.as_ref(),
                    PWF_POSITIONALS_SEPARATOR,
                    shorthand.as_str(),
                ],
                PWF_COMMAND_DURATION_MAX,
                PWF_TASK_OUTPUT_BYTES_MAX,
            )
            .await
            .map_err(|error| match error {
                TaskTrackerError::Failed { reason } if added_unread(&reason) => {
                    TaskTrackerError::AddUnconfirmed { reason }
                }
                error => error,
            })?;
        serde_json::from_slice(&stdout)
            .map_err(anyhow::Error::from)
            .and_then(tracked_task)
            .context("pwf printed an added task mimux cannot read")
            .map_err(TaskTrackerError::Undecodable)
    }

    async fn draft_task(
        &self,
        project: &ProjectId,
        shorthand: &TrackedTaskShorthand,
    ) -> Result<TrackedTaskDraft, TaskTrackerError> {
        let stdout = self
            .read(
                &[
                    "task",
                    "add",
                    "--dry-run",
                    "--json",
                    project.as_ref(),
                    PWF_POSITIONALS_SEPARATOR,
                    shorthand.as_str(),
                ],
                PWF_COMMAND_DURATION_MAX,
                PWF_TASK_OUTPUT_BYTES_MAX,
            )
            .await?;
        decode_draft(&stdout)
            .context("pwf printed a draft task mimux cannot read")
            .map_err(TaskTrackerError::Undecodable)
    }
}

/// pwf's stderr without clap's usage block, trimmed and bounded, or its exit status when it
/// printed nothing there.
fn failure_reason(output: &InspectionOutput) -> String {
    let stderr = String::from_utf8_lossy(&output.stderr);
    let stderr = stderr
        .split_once(PWF_USAGE_SEPARATOR)
        .map_or(&*stderr, |(reason, _usage)| reason)
        .trim();
    if stderr.is_empty() {
        return output.status.to_string();
    }
    match stderr.char_indices().nth(PWF_FAILURE_REASON_CHARS_MAX) {
        Some((end, _)) => format!("{}…", &stderr[..end]),
        None => stderr.to_owned(),
    }
}

/// Whether pwf's `reason` says it added a task but failed to read it back: it exits with 1 then,
/// as for an add it refused.
fn added_unread(reason: &str) -> bool {
    let reason = reason.strip_prefix(PWF_ERROR_PREFIX).unwrap_or(reason);
    reason
        .strip_prefix(PWF_ADDED_UNREAD_PREFIX)
        .and_then(|rest| rest.split_once(PWF_ADDED_UNREAD_INFIX))
        .is_some_and(|(id, _)| AgentTaskId::try_new(id.to_owned()).is_ok())
}

/// Reads the listing, leaving out the tasks whose fields do not parse, which it counts.
fn decode_listing(stdout: &[u8]) -> Result<TrackedTaskListing, TaskTrackerError> {
    let entries: Vec<serde_json::Value> = serde_json::from_slice(stdout)
        .context("pwf listed tasks as something other than a JSON array")
        .map_err(TaskTrackerError::Undecodable)?;
    let mut listing = TrackedTaskListing::default();
    for entry in entries {
        match listed_task(entry) {
            Ok(task) => listing.tasks.push(task),
            Err(error) => {
                listing.skipped_task_count = listing.skipped_task_count.saturating_add(1);
                tracing::warn!(
                    error = format!("{error:#}"),
                    "pwf listed a task mimux cannot read"
                );
            }
        }
    }
    Ok(listing)
}

fn listed_task(entry: serde_json::Value) -> anyhow::Result<TrackedTask> {
    let task: PwfListedTask = serde_json::from_value(entry)?;
    let id = task.id.clone();
    tracked_task(task).with_context(|| format!("task {id}"))
}

fn tracked_task(task: PwfListedTask) -> anyhow::Result<TrackedTask> {
    Ok(TrackedTask {
        id: AgentTaskId::try_new(task.id)?,
        title: TrackedTaskTitle::from_text(&task.title).context("its title is blank")?,
        effort: task.effort.map(|tier| tier.parse()).transpose()?,
        priority: task.priority.map(|tier| tier.parse()).transpose()?,
        created_on: task.created.parse().context("its creation date")?,
        blocked_by: task
            .blocked_by
            .unwrap_or_default()
            .into_iter()
            .map(AgentTaskId::try_new)
            .collect::<Result<_, _>>()
            .context("its blockers")?,
        claim: task
            .claim
            .map(|claim| {
                Ok::<_, anyhow::Error>(TrackedTaskClaim {
                    agent: TrackedTaskClaimAgent::from_text(&claim.agent)
                        .context("its claim names no agent")?,
                    box_name: claim
                        .box_name
                        .as_deref()
                        .and_then(TrackedTaskBoxName::from_text),
                })
            })
            .transpose()?,
        body: TrackedTaskBody::from_text(task.body),
    })
}

fn decode_draft(stdout: &[u8]) -> anyhow::Result<TrackedTaskDraft> {
    let draft: PwfDraft = serde_json::from_slice(stdout)?;
    Ok(TrackedTaskDraft {
        title: TrackedTaskTitle::from_text(&draft.title).context("its title is blank")?,
        body: TrackedTaskBody::from_text(draft.body),
    })
}

/// Reads the options, leaving out the agents and efforts mimux does not know.
fn decode_session_options(stdout: &[u8]) -> anyhow::Result<TaskSessionOptions> {
    let options: PwfSessionOptions = serde_json::from_slice(stdout)?;
    let snippets = options
        .snippets
        .into_iter()
        .map(|snippet| {
            Ok::<_, anyhow::Error>(TaskSessionSnippet {
                id: TaskSessionSnippetId::try_new(snippet.id).context("a snippet ID")?,
                text: snippet.text,
            })
        })
        .collect::<Result<_, _>>()?;
    let agents = options
        .agents
        .into_iter()
        .filter_map(|agent| Some((harness(&agent.id)?, agent.accounts)))
        .map(|(harness, accounts)| {
            Ok::<_, anyhow::Error>(TaskSessionAgent {
                harness,
                accounts: accounts
                    .into_iter()
                    .map(AgentAccountName::try_new)
                    .collect::<Result<_, _>>()
                    .with_context(|| format!("the accounts of {}", harness.command()))?,
            })
        })
        .collect::<Result<_, _>>()?;
    let defaults = options.defaults;
    let model_efforts = defaults
        .model_efforts
        .into_iter()
        .map(|(model, effort)| {
            Ok::<_, anyhow::Error>(TaskSessionModelEffort {
                model: AgentModelName::try_new(model)?,
                effort: effort.parse()?,
            })
        })
        .collect::<Result<_, _>>()
        .context("the model efforts")?;
    Ok(TaskSessionOptions {
        snippets,
        agents,
        efforts: options
            .efforts
            .iter()
            .filter_map(|effort| effort.parse().ok())
            .collect(),
        defaults: TaskSessionDefaults {
            agent: AgentChoice {
                harness: harness(&defaults.agent)
                    .with_context(|| format!("the default agent {}", defaults.agent))?,
                account: defaults
                    .account
                    .map(AgentAccountName::try_new)
                    .transpose()
                    .context("the default account")?,
            },
            model: defaults
                .model
                .map(AgentModelName::try_new)
                .transpose()
                .context("the default model")?,
            effort: defaults.effort.parse().context("the default effort")?,
            model_efforts,
            effort_fallback: defaults
                .effort_fallback
                .parse()
                .context("the fallback effort")?,
        },
    })
}

/// The agent pwf names `id`, as its `--agent` takes it.
fn harness(id: &str) -> Option<AgentHarness> {
    AgentHarness::ALL
        .into_iter()
        .find(|harness| harness.command() == id)
}

#[cfg(all(test, unix))]
#[allow(clippy::unwrap_used, reason = "test setup and assertions")]
mod tests {
    use mimux_models::{task_session::TaskSessionEffort, task_tracker::TrackedTaskTier};

    use super::*;
    use crate::multiplexer::tests::fixture_executable;

    /// Two active tasks as pwf lists them, the second claimed and blocked, then one with an
    /// effort pwf does not grade.
    const LISTING: &str = r#"[
      {"id": "ALP-0002", "project": "Alpha", "title": "draw the  chart", "status": "active",
       "created": "2026-03-04", "completed": null, "commits": null, "tags": null,
       "effort": null, "priority": "high", "blocked_by": null, "group": null,
       "followup": null, "claim": null, "body": "Goals"},
      {"id": "BET-0010", "project": "Beta", "title": "ship", "status": "active",
       "created": "2026-03-05", "completed": null, "commits": null, "tags": ["release"],
       "effort": "highest", "priority": "low", "blocked_by": ["BET-0009", "ALP-0002"],
       "group": "launch", "followup": true,
       "claim": {"agent": "claude", "box_name": "desk", "session_id": "s-1",
                 "conversation_id": null, "claimed_at": "2026-03-05T10:00:00Z"},
       "body": "Plan", "colour": "teal"},
      {"id": "BET-0011", "project": "Beta", "title": "later", "status": "active",
       "created": "2026-03-06", "effort": "colossal", "priority": "low",
       "blocked_by": [], "claim": null, "body": ""}
    ]"#;

    const SESSION_OPTIONS: &str = r#"{
      "snippets": [{"id": "w", "text": null}, {"id": "g", "text": "Use git"}],
      "agents": [{"id": "claude", "accounts": ["alt", "work"]}, {"id": "codex", "accounts": []},
                 {"id": "gemini", "accounts": []}],
      "efforts": ["low", "medium", "high", "xhigh", "max", "ultra"],
      "defaults": {"agent": "claude", "account": "alt", "model": "opus", "effort": "xhigh",
                   "model_efforts": {"sonnet": "high"}, "effort_fallback": "medium"},
      "version": 2
    }"#;

    /// A pwf that records its arguments in `arguments` beside it and runs `script`.
    fn pwf(script: &str) -> (tempfile::TempDir, PwfTasks) {
        let (directory, executable) = fixture_executable(
            "pwf",
            &format!("printf '%s\\n' \"$*\" > \"$(dirname \"$0\")/arguments\"\n{script}"),
        );
        (directory, PwfTasks::at(executable))
    }

    fn printing(output: &str) -> (tempfile::TempDir, PwfTasks) {
        let (directory, tasks) = pwf("cat \"$(dirname \"$0\")/output\"");
        std::fs::write(directory.path().join("output"), output).unwrap();
        (directory, tasks)
    }

    fn arguments(directory: &tempfile::TempDir) -> String {
        std::fs::read_to_string(directory.path().join("arguments")).unwrap()
    }

    fn id(id: &str) -> AgentTaskId {
        AgentTaskId::try_new(id.to_owned()).unwrap()
    }

    #[tokio::test]
    async fn tasks_come_from_pwf() {
        let (_directory, executable) = fixture_executable(
            "pwf",
            r#"printf '{"id":"%s","title":"agents: report","status":"active","body":"Goals","tags":[]}' "$3""#,
        );
        let tasks = PwfTasks::at(executable);
        assert_eq!(
            tasks.task(&id("MUX-0290")).await.unwrap(),
            Some(TrackedTaskSummary {
                title: "agents: report".to_owned(),
                status: "active".to_owned(),
            })
        );
    }

    #[tokio::test]
    async fn unknown_tasks_are_missing_and_other_failures_are_errors() {
        let (_directory, missing) =
            fixture_executable("pwf", "echo 'error: Task not found' >&2\nexit 1");
        assert_eq!(
            PwfTasks::at(missing).task(&id("MUX-0290")).await.unwrap(),
            None
        );
        let (_directory, broken) = fixture_executable("pwf", "echo 'server down' >&2\nexit 9");
        let error = PwfTasks::at(broken)
            .task(&id("MUX-0290"))
            .await
            .unwrap_err();
        assert!(error.to_string().contains("server down"), "{error:#}");
    }

    #[tokio::test]
    async fn active_tasks_of_every_project_list_with_what_mimux_shows() {
        let (directory, tasks) = printing(LISTING);
        let listing = tasks.active_tasks().await.unwrap();

        assert_eq!(
            arguments(&directory),
            "task list --all --status active --long=json\n"
        );
        assert_eq!(listing.skipped_task_count, 1);
        assert_eq!(listing.tasks.len(), 2, "{listing:?}");
        let (first, second) = (&listing.tasks[0], &listing.tasks[1]);
        assert_eq!(
            first,
            &TrackedTask {
                id: id("ALP-0002"),
                title: TrackedTaskTitle::try_new("draw the chart".to_owned()).unwrap(),
                effort: None,
                priority: Some(TrackedTaskTier::High),
                created_on: jiff::civil::date(2026, 3, 4),
                blocked_by: Vec::new(),
                claim: None,
                body: TrackedTaskBody::from_text("Goals".to_owned()),
            }
        );
        assert_eq!(second.effort, Some(TrackedTaskTier::Highest));
        assert_eq!(second.blocked_by, [id("BET-0009"), id("ALP-0002")]);
        assert_eq!(
            second.claim,
            Some(TrackedTaskClaim {
                agent: TrackedTaskClaimAgent::try_new("claude".to_owned()).unwrap(),
                box_name: Some(TrackedTaskBoxName::try_new("desk".to_owned()).unwrap()),
            })
        );
    }

    #[tokio::test]
    async fn a_body_past_the_preview_bound_is_cut() {
        let body = "a".repeat(mimux_models::task_tracker::TRACKED_TASK_BODY_BYTES_MAX + 1);
        let (_directory, tasks) = printing(&format!(
            r#"[{{"id": "ALP-1", "title": "long", "created": "2026-03-04", "effort": null,
                 "priority": null, "blocked_by": null, "claim": null, "body": "{body}"}}]"#
        ));
        let listing = tasks.active_tasks().await.unwrap();
        assert!(listing.tasks[0].body.is_cut());
    }

    #[tokio::test]
    async fn a_draft_body_past_the_preview_bound_is_cut_and_a_blank_title_is_unreadable() {
        let project = ProjectId::try_new("ALP".to_owned()).unwrap();
        let shorthand = TrackedTaskShorthand::try_new("long / item".to_owned()).unwrap();
        let body = "a".repeat(mimux_models::task_tracker::TRACKED_TASK_BODY_BYTES_MAX + 1);
        let (_directory, tasks) = printing(&format!(
            r#"{{"id": null, "title": "long", "status": "active", "body": "{body}"}}"#
        ));
        let draft = tasks.draft_task(&project, &shorthand).await.unwrap();
        assert_eq!(draft.title.as_ref(), "long");
        assert!(draft.body.is_cut());

        let (_directory, tasks) = printing(r#"{"id": null, "title": " ", "body": ""}"#);
        let untitled = tasks.draft_task(&project, &shorthand).await;
        assert!(
            matches!(untitled, Err(TaskTrackerError::Undecodable(_))),
            "{untitled:?}"
        );
    }

    #[tokio::test]
    async fn an_added_task_pwf_could_not_read_back_is_unconfirmed_unlike_a_refused_one() {
        let project = ProjectId::try_new("ALP".to_owned()).unwrap();
        let shorthand = TrackedTaskShorthand::try_new("fix the chart".to_owned()).unwrap();
        let request_id = TrackedTaskRequestId::try_new("picker-7".to_owned()).unwrap();
        let unread =
            "error: Added task ALP-0003, but reading it back failed: pwf-server did not answer";
        let (_directory, tasks) = pwf(&format!("echo '{unread}' >&2\nexit 1"));
        let added = tasks.add_task(&project, &shorthand, &request_id).await;
        assert!(
            matches!(&added, Err(TaskTrackerError::AddUnconfirmed { reason }) if reason == unread),
            "{added:?}"
        );

        let (_directory, tasks) =
            pwf("echo 'error: task body shorthand must start with a nonempty title' >&2\nexit 1");
        let refused = tasks.add_task(&project, &shorthand, &request_id).await;
        assert!(
            matches!(refused, Err(TaskTrackerError::Failed { .. })),
            "{refused:?}"
        );
    }

    #[tokio::test]
    async fn session_options_keep_pwf_order_and_leave_out_what_mimux_cannot_run() {
        let (directory, tasks) = printing(SESSION_OPTIONS);
        let options = tasks.session_options().await.unwrap();

        assert_eq!(arguments(&directory), "session-options --json\n");
        let account = |name: &str| AgentAccountName::try_new(name.to_owned()).unwrap();
        let model = |name: &str| AgentModelName::try_new(name.to_owned()).unwrap();
        assert_eq!(
            options,
            TaskSessionOptions {
                snippets: vec![
                    TaskSessionSnippet {
                        id: TaskSessionSnippetId::worktree(),
                        text: None,
                    },
                    TaskSessionSnippet {
                        id: TaskSessionSnippetId::try_new("g".to_owned()).unwrap(),
                        text: Some("Use git".to_owned()),
                    },
                ],
                agents: vec![
                    TaskSessionAgent {
                        harness: AgentHarness::ClaudeCode,
                        accounts: vec![account("alt"), account("work")],
                    },
                    TaskSessionAgent {
                        harness: AgentHarness::Codex,
                        accounts: Vec::new(),
                    },
                ],
                efforts: TaskSessionEffort::ALL.to_vec(),
                defaults: TaskSessionDefaults {
                    agent: AgentChoice {
                        harness: AgentHarness::ClaudeCode,
                        account: Some(account("alt")),
                    },
                    model: Some(model("opus")),
                    effort: TaskSessionEffort::Xhigh,
                    model_efforts: vec![TaskSessionModelEffort {
                        model: model("sonnet"),
                        effort: TaskSessionEffort::High,
                    }],
                    effort_fallback: TaskSessionEffort::Medium,
                },
            }
        );
    }

    #[tokio::test]
    async fn failures_say_whether_pwf_is_missing_unreachable_or_failing() {
        let missing = PwfTasks::at("/nonexistent/pwf").active_tasks().await;
        assert!(
            matches!(missing, Err(TaskTrackerError::NotInstalled)),
            "{missing:?}"
        );

        let (_directory, tasks) = pwf("echo 'error: cannot connect to pwf-server' >&2\nexit 69");
        let unreachable = tasks.session_options().await;
        assert!(
            matches!(&unreachable, Err(TaskTrackerError::Unreachable { reason })
                if reason == "error: cannot connect to pwf-server"),
            "{unreachable:?}"
        );

        let (_directory, tasks) = pwf("echo 'error: invalid session.toml' >&2\nexit 1");
        let failed = tasks.session_options().await;
        assert!(
            matches!(&failed, Err(TaskTrackerError::Failed { reason })
                if reason == "error: invalid session.toml"),
            "{failed:?}"
        );

        let (_directory, tasks) = printing(r#"{"tasks": []}"#);
        let undecodable = tasks.active_tasks().await;
        assert!(
            matches!(undecodable, Err(TaskTrackerError::Undecodable(_))),
            "{undecodable:?}"
        );
    }

    /// A paused clock moves to the next timer whenever the runtime waits on pwf alone.
    #[tokio::test(start_paused = true)]
    async fn pwf_is_bounded_in_time() {
        let (_directory, tasks) = pwf("exec sleep 30");
        let timed_out = tasks.session_options().await;
        assert!(
            matches!(timed_out, Err(TaskTrackerError::TimedOut { .. })),
            "{timed_out:?}"
        );
    }

    #[tokio::test]
    async fn pwf_is_bounded_in_output() {
        let (_directory, tasks) = pwf(&format!(
            "head -c {} /dev/zero",
            PWF_LISTING_OUTPUT_BYTES_MAX + 1
        ));
        let oversized = tasks.active_tasks().await;
        assert!(
            matches!(
                oversized,
                Err(TaskTrackerError::OutputTooLarge {
                    bytes_max: PWF_LISTING_OUTPUT_BYTES_MAX
                })
            ),
            "{oversized:?}"
        );
    }
}
