use std::fmt::Write as _;
mod confirmation;
mod inspection;
mod load_records;
mod task_grouping;
mod task_mutation;

use std::{path::PathBuf, time::Duration};

use anyhow::{Context as _, Result, anyhow, bail, ensure};
use confirmation::UiPrompt;
pub(crate) use load_records::{OpenTasks, load_open_tasks};
use load_records::{list_tasks, load, task_status};
use pwf_client::{PwfClient, pb};
use pwf_models::{
    project::ProjectId,
    revision::ContentRevision,
    task::{FoldChoice, TaskGroupPath, TaskId, TaskStatus},
};
use task_mutation::submit;
use tokio::sync::{mpsc, oneshot};

use crate::{
    browser::{Project, ProjectScope, Snapshot, StatusFilter},
    draft::{Draft, Mutation, TaskAction, TaskGrouping, TaskTarget},
    grouping_review::{GroupingDecision, Proposal},
    references,
};

pub(super) const OPERATION_TIMEOUT: Duration = Duration::from_secs(30);
/// Outlasts the client's own proposal deadline, so its clearer timeout reports first.
const PROPOSAL_WORK_TIMEOUT: Duration =
    Duration::from_secs(pwf_client::task::PROPOSAL_TIMEOUT.as_secs() + 10);

pub(super) enum Work {
    Load {
        scope: ProjectScope,
        status: StatusFilter,
    },
    NewTask(ProjectId),
    LocateTask(TaskId),
    Action {
        id: TaskId,
        action: TaskAction,
    },
    Blockers {
        exclude: TaskId,
    },
    Submit(Mutation),
    Inspect {
        project: Option<ProjectId>,
        task: Option<TaskId>,
        status: StatusFilter,
    },
    /// Asks the grouping model about one project; changes nothing.
    ProposeGrouping(ProjectId),
    ApplyGrouping(GroupingDecision),
}

impl Work {
    pub fn writes(&self) -> bool {
        matches!(
            self,
            Self::Submit(_)
                | Self::ApplyGrouping(_)
                | Self::Action {
                    action: TaskAction::Complete
                        | TaskAction::Backlog
                        | TaskAction::Activate
                        | TaskAction::Delete,
                    ..
                }
        )
    }

    fn timeout(&self) -> Duration {
        match self {
            Self::ProposeGrouping(_) => PROPOSAL_WORK_TIMEOUT,
            _ => OPERATION_TIMEOUT,
        }
    }
}

pub(super) struct Blocker {
    pub id: TaskId,
    pub title: String,
    pub status: TaskStatus,
}

pub(super) struct Question {
    pub title: String,
    pub lines: Vec<String>,
}

pub(super) enum Outcome {
    Loaded(Snapshot),
    Draft(Box<Draft>),
    Blockers {
        candidates: Vec<Blocker>,
        hidden: u64,
    },
    Saved {
        message: String,
    },
    Exported(PathBuf),
    Aborted,
    LocatedTask {
        id: TaskId,
        path: PathBuf,
        status: TaskStatus,
    },
    Inspected {
        snapshot: Snapshot,
        revision: Option<ContentRevision>,
        current: String,
    },
    GroupingProposals(Vec<Proposal>),
}

pub(super) enum WorkerEvent {
    Projects {
        id: u64,
        projects: Vec<Project>,
    },
    Finished {
        id: u64,
        result: Result<Outcome, String>,
    },
    Confirm {
        id: u64,
        question: Question,
        reply: oneshot::Sender<bool>,
    },
}

pub(super) async fn run(work: Work, id: u64, events: mpsc::Sender<WorkerEvent>) {
    let result = tokio::time::timeout(work.timeout(), perform_work(work, id, events.clone()))
        .await
        .map_err(|_| {
            anyhow!("The operation timed out. Inspect saved state before retrying a write.")
        })
        .and_then(std::convert::identity)
        .map_err(|error| describe_error(&error));
    let _ = events.send(WorkerEvent::Finished { id, result }).await;
}

pub(crate) fn describe_error(error: &anyhow::Error) -> String {
    if let Some(status) = error
        .chain()
        .find_map(|cause| cause.downcast_ref::<tonic::Status>())
    {
        return match status.code() {
            tonic::Code::Aborted => "The task changed after it was read.".into(),
            _ => status.message().to_string(),
        };
    }
    format!("{error:#}")
}

async fn perform_work(work: Work, id: u64, events: mpsc::Sender<WorkerEvent>) -> Result<Outcome> {
    if let Work::Submit(Mutation::Export { path, references }) = work {
        return tokio::task::spawn_blocking(move || {
            references::export(&path, &references)?;
            Ok(Outcome::Exported(path))
        })
        .await?;
    }
    let client = PwfClient::connect_local()
        .await
        .context("Cannot connect to pwf-server. Run `pwf doctor`; press r to reconnect.")?;
    let prompt = UiPrompt {
        events: events.clone(),
        id,
    };
    match work {
        Work::Load { scope, status } => Ok(Outcome::Loaded(
            load(&client, scope, status, id, &events).await?,
        )),
        Work::NewTask(project) => Ok(Outcome::Draft(Box::new(
            task_template(&client, project).await?,
        ))),
        Work::LocateTask(id) => locate_task(&client, id).await,
        Work::Action { id, action } => task_action(&client, id, action, prompt).await,
        Work::Blockers { exclude } => {
            let (tasks, hidden) =
                list_tasks(&client, &ProjectScope::All, StatusFilter::All, Ok).await?;
            let mut blockers = Vec::new();
            for task in tasks {
                let id = TaskId::try_new(task.id)?;
                if id != exclude {
                    blockers.push(Blocker {
                        id,
                        title: task.heading,
                        status: task_status(task.status)?,
                    });
                }
            }
            Ok(Outcome::Blockers {
                candidates: blockers,
                hidden,
            })
        }
        Work::Submit(mutation) => submit(&client, mutation, prompt).await,
        Work::Inspect {
            project,
            task,
            status,
        } => inspection::inspect(&client, project, task, status, id, &events).await,
        Work::ProposeGrouping(project) => task_grouping::propose(&client, project).await,
        Work::ApplyGrouping(decision) => task_grouping::apply(&client, decision).await,
    }
}

async fn locate_task(client: &PwfClient, id: TaskId) -> Result<Outcome> {
    let record = client
        .task()
        .get_task_record(pb::GetTaskRecordRequest { id: id.to_string() })
        .await?
        .record
        .context("The server omitted the task record.")?;
    Ok(Outcome::LocatedTask {
        id,
        path: record.locator.into(),
        status: task_status(record.status)?,
    })
}

/// Reads the task's group and fold choice with its project's groups for completion.
async fn task_grouping(client: &PwfClient, id: &TaskId) -> Result<TaskGrouping> {
    let tasks = client.task();
    let (record, groups) = tokio::try_join!(
        tasks.get_task_record(pb::GetTaskRecordRequest { id: id.to_string() }),
        tasks.list_task_groups(pb::ListTaskGroupsRequest {
            project_id: id.project_id().to_string(),
        }),
    )?;
    Ok(TaskGrouping {
        group: record
            .group
            .map(|path| path.parse::<TaskGroupPath>())
            .transpose()
            .context("The server returned an invalid group path.")?,
        fold_choice: record
            .fold_choice
            .map(|choice| match pb::TaskFoldChoice::try_from(choice) {
                Ok(pb::TaskFoldChoice::Followup) => Ok(FoldChoice::Followup),
                Ok(pb::TaskFoldChoice::Independent) => Ok(FoldChoice::Independent),
                Ok(pb::TaskFoldChoice::Unspecified) | Err(_) => {
                    Err(anyhow!("The server returned an invalid fold choice."))
                }
            })
            .transpose()?,
        group_paths: groups.groups.into_iter().map(|group| group.path).collect(),
    })
}

async fn task_template(client: &PwfClient, project: ProjectId) -> Result<Draft> {
    let response = client
        .task()
        .get_task_body_sections(pb::GetTaskBodySectionsRequest {
            project_id: Some(project.to_string()),
        })
        .await?;
    ensure!(
        !response.sections.is_empty(),
        "The server returned an empty task template."
    );
    let mut template = String::new();
    for section in response.sections {
        ensure!(
            (1..=6).contains(&section.heading_level),
            "The server returned an invalid heading level."
        );
        write!(
            template,
            "{} {}\n\n",
            "#".repeat(section.heading_level as usize),
            section.header
        )?;
    }
    Ok(Draft::new_task(project, response.preset, &template))
}

async fn task_action(
    client: &PwfClient,
    id: TaskId,
    action: TaskAction,
    prompt: UiPrompt,
) -> Result<Outcome> {
    match action {
        TaskAction::Activate => return submit(client, Mutation::Activate(id), prompt).await,
        TaskAction::Delete => return submit(client, Mutation::Delete(id), prompt).await,
        TaskAction::Backlog => return submit(client, Mutation::Backlog(id), prompt).await,
        _ => {}
    }
    let target = TaskTarget::from(
        client
            .task()
            .get_task(pb::GetTaskRequest { id: id.to_string() })
            .await?,
    );
    match action {
        TaskAction::Metadata => Ok(Outcome::Draft(Box::new(Draft::metadata(
            target,
            task_grouping(client, &id).await?,
        )))),
        TaskAction::Tier(field) => Ok(Outcome::Draft(Box::new(Draft::tier(target, field)))),
        TaskAction::CompleteReport => Ok(Outcome::Draft(Box::new(Draft::report(target, false)))),
        TaskAction::Cancel => Ok(Outcome::Draft(Box::new(Draft::report(target, true)))),
        TaskAction::Complete => {
            submit(
                client,
                Mutation::Complete {
                    target,
                    report: None,
                    commits: Vec::new(),
                },
                prompt,
            )
            .await
        }
        TaskAction::Backlog | TaskAction::Activate | TaskAction::Delete => {
            bail!("Unsupported task action.")
        }
    }
}
