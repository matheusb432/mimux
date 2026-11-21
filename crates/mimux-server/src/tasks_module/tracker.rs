//! The task tracker port over the tasks module in process: the tasks agents' sessions name, the
//! active tasks the task picker lists, the choices `pwf session` accepts, and adding tasks from
//! shorthand, each answered by the module's own handler.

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
        TrackedTaskDraft, TrackedTaskGroup, TrackedTaskListing, TrackedTaskRequestId,
        TrackedTaskShorthand, TrackedTaskTier, TrackedTaskTitle,
    },
};
use pwf_models::{
    session::{
        Agent, SessionEffort,
        options::{SessionChoices, SessionOptions, SessionSnippetOption},
    },
    settings::SessionSettings,
};
use pwf_wire::pb;

use super::TasksSlot;

/// Lists at most this many active tasks per page, as `pwf task list` pages them.
const LISTING_PAGE_SIZE: u32 = 200;
/// Bounds the pages one listing reads, which keeps its tasks, each with a preview-sized body,
/// within a response.
const LISTING_PAGES_MAX: usize = 10;

/// The tasks module once it started, as the task tracker port.
#[derive(Clone, Default)]
pub(crate) struct ModuleTaskTracker(pub(crate) TasksSlot);

impl ModuleTaskTracker {
    fn module(&self) -> Result<&pwf_server::TasksModule, TaskTrackerError> {
        self.0
            .get()
            .map(AsRef::as_ref)
            .ok_or_else(|| TaskTrackerError::Unreachable {
                reason: "the tasks module did not start; mimux-server's log says why".into(),
            })
    }
}

fn status_error(status: &tonic::Status) -> TaskTrackerError {
    match status.code() {
        tonic::Code::Unavailable | tonic::Code::DeadlineExceeded | tonic::Code::Cancelled => {
            TaskTrackerError::Unreachable {
                reason: status.message().to_owned(),
            }
        }
        _ => TaskTrackerError::Failed {
            reason: status.message().to_owned(),
        },
    }
}

impl TaskTracker for ModuleTaskTracker {
    async fn task(&self, id: &AgentTaskId) -> anyhow::Result<Option<TrackedTaskSummary>> {
        let module = self.module().map_err(anyhow::Error::from)?;
        match module.get_task(id.to_string()).await {
            Ok(response) => {
                let task = response
                    .task
                    .with_context(|| format!("the tasks module answered task {id} without it"))?;
                Ok(Some(TrackedTaskSummary {
                    title: task.title,
                    status: status_name(task.status).to_owned(),
                }))
            }
            Err(status)
                if matches!(
                    status.code(),
                    tonic::Code::NotFound | tonic::Code::InvalidArgument
                ) =>
            {
                Ok(None)
            }
            Err(status) => Err(anyhow::Error::from(status))
                .with_context(|| format!("reading task {id} from the tasks module")),
        }
    }

    async fn active_tasks(&self) -> Result<TrackedTaskListing, TaskTrackerError> {
        let module = self.module()?;
        let mut request = pb::ListTasksRequest {
            all: true,
            status: Some(pb::TaskStatusFilter::Active as i32),
            detail: pb::ListDetail::Preview as i32,
            page_size: LISTING_PAGE_SIZE,
            folding: pb::TaskListFolding::Flat as i32,
            ..pb::ListTasksRequest::default()
        };
        let mut listing = TrackedTaskListing::default();
        for _ in 0..LISTING_PAGES_MAX {
            let page = module
                .list_tasks(request.clone())
                .await
                .map_err(|status| status_error(&status))?;
            for task in page.tasks {
                list(&mut listing, task);
            }
            match page.next_page_token {
                Some(token) => request.page_token = Some(token),
                None => break,
            }
        }
        Ok(listing)
    }

    async fn session_options(&self) -> Result<TaskSessionOptions, TaskTrackerError> {
        let settings =
            self.module()?
                .session_settings()
                .await
                .map_err(|error| TaskTrackerError::Failed {
                    reason: format!("{error:#}"),
                })?;
        session_options(settings).map_err(TaskTrackerError::Undecodable)
    }

    async fn add_task(
        &self,
        project: &ProjectId,
        shorthand: &TrackedTaskShorthand,
        request_id: &TrackedTaskRequestId,
    ) -> Result<TrackedTask, TaskTrackerError> {
        let module = self.module()?;
        let created = module
            .create_task(pb::CreateTaskRequest {
                project_id: project.to_string(),
                content: Some(pb::create_task_request::Content::Shorthand(
                    shorthand.as_str().to_owned(),
                )),
                request_id: Some(request_id.to_string()),
                ..pb::CreateTaskRequest::default()
            })
            .await
            .map_err(|status| status_error(&status))?;
        let read = module
            .get_task(created.id.clone())
            .await
            .map_err(|status| TaskTrackerError::AddUnconfirmed {
                reason: format!(
                    "added task {}, but reading it back failed: {}",
                    created.id,
                    status.message()
                ),
            })?;
        read.task
            .context("the tasks module answered an added task without it")
            .and_then(added_task)
            .context("the tasks module added a task mimux cannot read")
            .map_err(TaskTrackerError::Undecodable)
    }

    async fn draft_task(
        &self,
        project: &ProjectId,
        shorthand: &TrackedTaskShorthand,
    ) -> Result<TrackedTaskDraft, TaskTrackerError> {
        let rendered = self
            .module()?
            .render_task_shorthand(pb::RenderTaskShorthandRequest {
                project_id: project.to_string(),
                shorthand: shorthand.as_str().to_owned(),
            })
            .await
            .map_err(|status| status_error(&status))?;
        Ok(TrackedTaskDraft {
            title: TrackedTaskTitle::from_text(&rendered.title)
                .context("its title is blank")
                .map_err(TaskTrackerError::Undecodable)?,
            body: TrackedTaskBody::from_text(rendered.body),
        })
    }
}

/// Lists `task`, or counts it skipped when its fields do not parse.
fn list(listing: &mut TrackedTaskListing, task: pb::ListedTask) {
    let id = task.id.clone();
    match listed_task(task) {
        Ok(task) => listing.tasks.push(task),
        Err(error) => {
            listing.skipped_task_count = listing.skipped_task_count.saturating_add(1);
            tracing::warn!(
                task = id,
                error = format!("{error:#}"),
                "the tasks module listed a task mimux cannot read"
            );
        }
    }
}

fn status_name(status: i32) -> &'static str {
    match pb::TaskStatus::try_from(status) {
        Ok(pb::TaskStatus::Active) => "active",
        Ok(pb::TaskStatus::Done) => "done",
        Ok(pb::TaskStatus::Cancelled) => "cancelled",
        Ok(pb::TaskStatus::Backlog) => "backlog",
        Ok(pb::TaskStatus::Unspecified) | Err(_) => "unknown",
    }
}

/// Effort and priority grade alike, from low to highest.
fn tier(value: i32) -> anyhow::Result<TrackedTaskTier> {
    match value {
        1 => Ok(TrackedTaskTier::Low),
        2 => Ok(TrackedTaskTier::Medium),
        3 => Ok(TrackedTaskTier::High),
        4 => Ok(TrackedTaskTier::Highest),
        _ => anyhow::bail!("tier {value} is not one pwf grades"),
    }
}

fn created_on(created_at: Option<&str>) -> anyhow::Result<jiff::civil::Date> {
    let created_at = created_at.context("it has no creation time")?;
    created_at
        .get(..10)
        .context("its creation time is not a date")?
        .parse()
        .context("its creation date")
}

fn blockers(blocked_by: Vec<String>) -> anyhow::Result<Vec<AgentTaskId>> {
    blocked_by
        .into_iter()
        .map(AgentTaskId::try_new)
        .collect::<Result<_, _>>()
        .context("its blockers")
}

fn listed_task(task: pb::ListedTask) -> anyhow::Result<TrackedTask> {
    Ok(TrackedTask {
        id: AgentTaskId::try_new(task.id)?,
        title: TrackedTaskTitle::from_text(&task.heading).context("its title is blank")?,
        effort: task.effort.map(tier).transpose()?,
        priority: task.priority.map(tier).transpose()?,
        created_on: created_on(task.created_at.as_deref())?,
        blocked_by: blockers(task.blocked_by)?,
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
        group: task
            .group
            .as_deref()
            .map(|group| TrackedTaskGroup::from_text(group).context("its group is blank"))
            .transpose()?,
        body: TrackedTaskBody::from_text(task.body),
    })
}

fn added_task(task: pb::Task) -> anyhow::Result<TrackedTask> {
    Ok(TrackedTask {
        id: AgentTaskId::try_new(task.id)?,
        title: TrackedTaskTitle::from_text(&task.title).context("its title is blank")?,
        effort: task.effort.map(tier).transpose()?,
        priority: task.priority.map(tier).transpose()?,
        created_on: created_on(task.created_at.as_deref())?,
        blocked_by: blockers(task.blocked_by)?,
        claim: None,
        // pwf's task carries no group; the listing that follows an add names it.
        group: None,
        body: TrackedTaskBody::from_text(task.body),
    })
}

/// The agent pwf calls `agent`, as its `--agent` takes it; `None` for one mimux does not run.
fn harness(agent: Agent) -> Option<AgentHarness> {
    AgentHarness::ALL
        .into_iter()
        .find(|harness| harness.command() == agent.as_str())
}

/// The choices `pwf session` accepts, as pwf offers them, keeping the agents mimux runs.
fn session_options(settings: SessionSettings) -> anyhow::Result<TaskSessionOptions> {
    let options = SessionOptions::new(settings);
    let snippets = options
        .snippets()
        .map(|snippet| {
            Ok::<_, anyhow::Error>(TaskSessionSnippet {
                id: TaskSessionSnippetId::try_new(snippet.id().to_owned())
                    .context("a snippet ID")?,
                text: match snippet {
                    SessionSnippetOption::Worktree => None,
                    SessionSnippetOption::Configured { text, .. } => {
                        Some(AsRef::<str>::as_ref(text).to_owned())
                    }
                },
            })
        })
        .collect::<Result<_, _>>()?;
    let agents = options
        .agents()
        .filter_map(|option| Some((harness(option.agent)?, option)))
        .map(|(harness, option)| {
            Ok::<_, anyhow::Error>(TaskSessionAgent {
                harness,
                accounts: option
                    .accounts
                    .into_iter()
                    .map(|name| AgentAccountName::try_new(AsRef::<str>::as_ref(name).to_owned()))
                    .collect::<Result<_, _>>()
                    .with_context(|| format!("the accounts of {}", option.agent.as_str()))?,
            })
        })
        .collect::<Result<_, _>>()?;
    let defaults = options.resolve(&SessionChoices::default());
    let settings = options.settings();
    Ok(TaskSessionOptions {
        snippets,
        agents,
        efforts: SessionEffort::ALL
            .into_iter()
            .filter_map(|effort| effort.as_str().parse().ok())
            .collect(),
        defaults: TaskSessionDefaults {
            agent: AgentChoice {
                harness: harness(defaults.agent)
                    .with_context(|| format!("the default agent {}", defaults.agent.as_str()))?,
                account: defaults
                    .account
                    .map(|account| AgentAccountName::try_new(account.to_string()))
                    .transpose()
                    .context("the default account")?,
            },
            model: defaults
                .model
                .map(|model| AgentModelName::try_new(model.into_inner()))
                .transpose()
                .context("the default model")?,
            effort: defaults
                .effort
                .as_str()
                .parse()
                .context("the default effort")?,
            model_efforts: settings
                .model_efforts()
                .iter()
                .map(|(model, effort)| {
                    Ok::<_, anyhow::Error>(TaskSessionModelEffort {
                        model: AgentModelName::try_new(AsRef::<str>::as_ref(model).to_owned())?,
                        effort: effort.as_str().parse()?,
                    })
                })
                .collect::<Result<_, _>>()
                .context("the model efforts")?,
            effort_fallback: settings
                .effort()
                .as_str()
                .parse()
                .context("the fallback effort")?,
        },
    })
}

#[cfg(test)]
mod tests;
