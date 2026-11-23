//! Prepares one session up to its confirmation: gathers what the plan depends on, then decides the
//! plan, without mutating any note or starting any agent.

mod session_facts;
mod session_prompt;

use std::sync::Arc;

use askama::Template;
use pwf_models::{
    project::{ProjectId, ProjectName},
    session::{
        Agent, AgentAccountName, LAUNCH_PROMPT_BYTES_MAX, LaunchPrompt, PushedPromptError,
        SessionEffort, SessionSnippetId, SessionThreadTitle, SessionWorkingDirectory,
        SessionWorkingDirectoryError,
    },
    settings::{SessionSettings, TaskTitleSeparator, UserSettings},
    task::{TaskId, TaskStatus},
};
use pwf_wire::task::{
    TaskHeading, TaskLaunch,
    session::{
        AgentLaunch, DispatchConfirmation, PlanSession, PreparedSessionDispatch,
        PreparedTaskRevision, ResolvedAgent, SessionPlan, SessionTaskHeading,
    },
};
use thiserror::Error;

use self::session_facts::{LaunchableTask, SessionFacts};
use crate::{
    ports::{
        project_directory::ProjectDirectoryClient,
        project_store::ProjectStore,
        project_worktree::ProjectWorktreeClient,
        task_vault::TaskVault,
        user_settings::{UserSettingsLoadError, UserSettingsReader},
    },
    project::runtime_path,
    task::{resolve_task_project::ResolveTaskProjectError, task_claims::TaskClaims},
};

#[derive(Debug, Error)]
pub enum PrepareSessionError {
    #[error("unknown {agent} account '{name}'; {}", configured_accounts(*.agent, .configured))]
    UnknownAccount {
        agent: Agent,
        name: AgentAccountName,
        configured: Vec<AgentAccountName>,
    },
    #[error("unknown session snippet '{id}'; configure it in pwf/session.toml")]
    UnknownSnippet { id: SessionSnippetId },
    #[error("composed session context is invalid: {0}")]
    SessionContext(#[source] PushedPromptError),
    #[error(transparent)]
    Settings(#[from] UserSettingsLoadError),
    #[error(transparent)]
    ResolveProject(#[from] ResolveTaskProjectError),
    #[error("Task not found: {id}")]
    TaskNotFound { id: TaskId },
    #[error("Task '{id}' is {status}; only active tasks can start a session")]
    TaskNotActive { id: TaskId, status: TaskStatus },
    #[error(transparent)]
    InvalidTaskMetadata(anyhow::Error),
    #[error("reading task '{id}' failed: {source}")]
    ReadTask {
        id: TaskId,
        #[source]
        source: anyhow::Error,
    },
    #[error("Task '{id}' is not launchable: {launch}")]
    NotLaunchable { id: TaskId, launch: TaskLaunch },
    #[error(
        "project '{project_id}' has no source path; set one with `pwf project edit {project_id} --source <path>` before starting a session"
    )]
    ProjectSourceMissing { project_id: ProjectId },
    #[error("Project path for '{project_id}' does not exist: {path}")]
    ProjectPathMissing {
        project_id: ProjectId,
        path: SessionWorkingDirectory,
    },
    #[error("Failed to render session title: {0}")]
    RenderThreadTitle(#[source] askama::Error),
    #[error("Invalid path for project '{project_id}': {source}")]
    InvalidProjectPath {
        project_id: ProjectId,
        #[source]
        source: SessionProjectPathError,
    },
    #[error(
        "the session prompt is {bytes} bytes, but a launch may pass it as one process argument of at most {LAUNCH_PROMPT_BYTES_MAX} bytes; select fewer tasks or shorten their bodies"
    )]
    PromptTooLong { bytes: usize },
    #[error("cannot start project '{project_id}' in a worktree: {source}")]
    Worktree {
        project_id: ProjectId,
        #[source]
        source: anyhow::Error,
    },
}

#[derive(Debug, Error)]
pub enum SessionProjectPathError {
    #[error(transparent)]
    Runtime(#[from] runtime_path::RuntimePathError),
    #[error(transparent)]
    WorkingDirectory(#[from] SessionWorkingDirectoryError),
}

/// What session planning reads besides tasks and projects.
pub struct SessionPlanningClients<P, S, W> {
    pub(crate) project_directory: P,
    pub(crate) settings: S,
    pub(crate) claims: Arc<TaskClaims>,
    pub(crate) worktrees: W,
}

impl<P, S, W> SessionPlanningClients<P, S, W> {
    #[must_use]
    pub fn new(project_directory: P, settings: S, claims: Arc<TaskClaims>, worktrees: W) -> Self {
        Self {
            project_directory,
            settings,
            claims,
            worktrees,
        }
    }
}

/// Validates every selected task and resolves the launch before confirmation or dispatch.
#[cqrsy::query]
pub async fn execute(
    command: &PlanSession,
    store: &impl TaskVault,
    project_store: &impl ProjectStore,
    home: &pwf_models::project::HomeDirectory,
    clients: &SessionPlanningClients<
        impl ProjectDirectoryClient,
        impl UserSettingsReader,
        impl ProjectWorktreeClient,
    >,
) -> Result<PreparedSessionDispatch, PrepareSessionError> {
    let settings = clients.settings.load()?;
    let resolved_agent = resolve_agent(command, settings.session())?;
    session_prompt::reject_unknown_snippets(&command.snippet_ids, settings.session().snippets())?;
    let facts = session_facts::gather(
        command,
        settings.session().worktree(),
        store,
        project_store,
        home,
        clients,
    )
    .await?;
    decide(command, &settings, resolved_agent, facts)
}

/// Resolves the agent, model, and effort once, from the request and then the user's settings.
fn resolve_agent(
    command: &PlanSession,
    defaults: &SessionSettings,
) -> Result<ResolvedAgent, PrepareSessionError> {
    let (agent, account) = match &command.agent {
        None => (defaults.agent(), defaults.account().cloned()),
        Some(selection) => match &selection.account {
            None => (selection.agent, None),
            Some(name) => {
                let accounts = defaults.accounts();
                let account = accounts.get(selection.agent, name).ok_or_else(|| {
                    PrepareSessionError::UnknownAccount {
                        agent: selection.agent,
                        name: name.clone(),
                        configured: accounts.names(selection.agent).cloned().collect(),
                    }
                })?;
                (selection.agent, Some(account))
            }
        },
    };
    let model = command
        .model_override
        .clone()
        .or_else(|| defaults.model_for_agent(agent));
    let effort = command
        .effort
        .unwrap_or_else(|| defaults.effort_for_model(model.as_ref()));
    Ok(ResolvedAgent {
        agent,
        account,
        model,
        effort,
    })
}

fn configured_accounts(agent: Agent, configured: &[AgentAccountName]) -> String {
    if configured.is_empty() {
        return format!("configure it under [accounts.{agent}] in pwf/session.toml");
    }
    let names = configured
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>();
    format!("configured: {}", names.join(", "))
}

/// Turns the gathered facts into the plan and what its confirmation shows, with no effects.
fn decide(
    command: &PlanSession,
    settings: &UserSettings,
    resolved_agent: ResolvedAgent,
    facts: SessionFacts,
) -> Result<PreparedSessionDispatch, PrepareSessionError> {
    let SessionFacts {
        project,
        first_task,
        other_tasks,
        warnings,
        working_directory,
        worktree,
    } = facts;
    let (context, snippets) = session_prompt::compose_session_context(
        command.pushed_prompt.as_ref(),
        &command.snippet_ids,
        settings.session().snippets(),
        worktree.as_ref(),
        &project.landing,
    )?;
    let task_contents = std::iter::once(&first_task)
        .chain(&other_tasks)
        .map(|LaunchableTask { record, .. }| {
            session_prompt::task_content(
                &record.locator,
                record.attachments.as_ref(),
                &record.source,
            )
        })
        .collect::<Vec<_>>();
    let task_contents = task_contents.iter().map(String::as_str).collect::<Vec<_>>();
    let prompt = session_prompt::launch_prompt(&task_contents, context.as_ref());
    let prompt_bytes = prompt.len();
    let prompt = LaunchPrompt::try_new(prompt).map_err(|_| PrepareSessionError::PromptTooLong {
        bytes: prompt_bytes,
    })?;
    let title = if command.task_ids.is_singleton() {
        thread_title(
            &first_task.heading,
            &project.title,
            command.task_ids.first(),
            &resolved_agent,
            settings.task_title_separator(),
        )
        .map_err(PrepareSessionError::RenderThreadTitle)?
    } else {
        command.task_ids.identity().to_string()
    };
    let confirmation = DispatchConfirmation {
        tasks: std::iter::once(&first_task)
            .chain(&other_tasks)
            .map(|LaunchableTask { record, heading }| SessionTaskHeading {
                id: record.id.clone(),
                heading: heading.clone(),
            })
            .collect(),
        created: first_task
            .record
            .created_at
            .map(pwf_models::task::TaskTimestamp::date),
        has_pushed_prompt: command.pushed_prompt.is_some(),
        snippets,
    };
    let task_revisions = std::iter::once(first_task)
        .chain(other_tasks)
        .map(|LaunchableTask { record, .. }| PreparedTaskRevision {
            task_id: record.id,
            revision: record.revision,
        })
        .collect();
    Ok(PreparedSessionDispatch {
        project: Box::new(project),
        plan: SessionPlan {
            launch: AgentLaunch {
                resolved_agent,
                task_ids: command.task_ids.clone(),
                title: SessionThreadTitle::new(title),
                project_path: working_directory,
                prompt,
            },
            worktree,
        },
        confirmation,
        warnings,
        task_revisions,
    })
}

#[derive(Template)]
#[template(path = "thread_title.txt")]
#[allow(
    dead_code,
    reason = "fields form the compile-time thread-title template context"
)]
struct ThreadTitleTemplate<'a> {
    task_id: &'a TaskId,
    task_id_brief: String,
    task_title: &'a str,
    project: &'a str,
    effort: SessionEffort,
    agent: &'static str,
    title_separator: &'a TaskTitleSeparator,
}

fn thread_title(
    heading: &TaskHeading,
    project: &ProjectName,
    task_id: &TaskId,
    resolved_agent: &ResolvedAgent,
    title_separator: &TaskTitleSeparator,
) -> Result<String, askama::Error> {
    ThreadTitleTemplate {
        title_separator,
        task_id,
        task_id_brief: task_id.compact(),
        task_title: heading.as_ref(),
        project: project.as_ref(),
        effort: resolved_agent.effort,
        agent: resolved_agent.agent.as_str(),
    }
    .render()
}
