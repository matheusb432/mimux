use std::convert::Infallible;

use pwf_client::{
    PwfClient,
    confirmation::{Confirmation, ConfirmationPrompt, ConfirmedRequestError},
    pb,
};
use schemars::JsonSchema;
use serde::Deserialize;

use crate::{
    ToolError,
    claims::ClaimHolder,
    vocabulary::{self, Status, TierChange},
};

#[derive(Debug, Deserialize, JsonSchema)]
pub(crate) struct Parameters {
    /// Task ID.
    id: String,
    /// done and cancelled close the task; active reopens it.
    status: Option<Status>,
    /// Completion or cancellation report. Without status, replaces a closed task's report.
    report: Option<String>,
    /// Commit range for done or cancelled, such as abc123..def456; without status, replaces a
    /// closed task's commits. Default for done: the commits since this agent claimed the task.
    commits: Option<String>,
    title: Option<String>,
    priority: Option<TierChange>,
    effort: Option<TierChange>,
    /// Replaces every tag; an empty list removes them. Letters, digits, and '_'; '-' becomes '_'.
    tags: Option<Vec<String>>,
    /// Replaces every blocker; an empty list removes them.
    blocked_by: Option<Vec<String>>,
    /// Group name or parent/child path, created if missing; names follow the tag rules. Empty
    /// removes the task from its group.
    group: Option<String>,
    /// For blocked tasks: true folds it under its blocker in lists, false keeps its own row.
    followup: Option<bool>,
}

pub(crate) async fn execute(
    client: &PwfClient,
    claims: &ClaimHolder,
    directory: Option<&std::path::Path>,
    parameters: Parameters,
) -> Result<String, ToolError> {
    let id = vocabulary::task_id(&parameters.id)?.into_string();
    let closing = matches!(parameters.status, Some(Status::Done | Status::Cancelled));
    let reopening = parameters.status.is_some() && !closing;
    if reopening && (parameters.report.is_some() || parameters.commits.is_some()) {
        return Err(ToolError::InvalidInput(
            "report and commits require status done or cancelled, or no status to amend a closed task"
                .to_string(),
        ));
    }
    let mut summary = None;
    let mut created_groups = Vec::new();
    if let Some(edit) = metadata_edit(&id, &parameters, closing)? {
        if closing {
            ensure_closable(client, &id).await?;
        }
        let updated = client.task().update_task(edit).await?;
        summary = updated.task;
        created_groups = updated.created_groups;
    }
    if let Some(status) = parameters.status {
        let commits = match (status, parameters.commits) {
            (_, Some(commits)) => Some(commits),
            (Status::Done, None) => claims.commits_since_claim(&id, directory).await,
            (_, None) => None,
        };
        let commits: Vec<String> = commits.into_iter().collect();
        summary = match status {
            Status::Done => {
                client
                    .task()
                    .complete_task(pb::CompleteTaskRequest {
                        id,
                        report: parameters.report,
                        commits,
                        expected_revision: None,
                    })
                    .await?
                    .task
            }
            Status::Cancelled => {
                client
                    .task()
                    .cancel_task(pb::CancelTaskRequest {
                        id,
                        report: parameters.report.unwrap_or_default(),
                        commits,
                        expected_revision: None,
                    })
                    .await?
                    .task
            }
            Status::Backlog => {
                match client
                    .task()
                    .backlog_task(pb::BacklogTaskRequest { id })
                    .await?
                    .outcome
                {
                    Some(
                        pb::backlog_task_response::Outcome::Backlogged(pb::BackloggedTask { task })
                        | pb::backlog_task_response::Outcome::AlreadyBacklogged(
                            pb::AlreadyBackloggedTask { task },
                        ),
                    ) => task,
                    None => None,
                }
            }
            Status::Active => activate(client, id).await?,
        };
    }
    let summary = summary.ok_or(ToolError::InvalidInput(
        "supply at least one change".to_string(),
    ))?;
    let mut output = format!(
        "{} [{}] {}\n",
        summary.id,
        vocabulary::status_label(summary.status),
        summary.title
    );
    vocabulary::push_created_groups(&mut output, &created_groups);
    Ok(output)
}

/// Refuses a close that would fail before its metadata edit writes anything.
async fn ensure_closable(client: &PwfClient, id: &str) -> Result<(), ToolError> {
    let record = client
        .task()
        .get_task_record(pb::GetTaskRecordRequest { id: id.to_string() })
        .await?
        .record
        .ok_or(ToolError::UnexpectedResponse("task record missing"))?;
    match pb::TaskStatus::try_from(record.status) {
        Ok(pb::TaskStatus::Active) => Ok(()),
        Ok(pb::TaskStatus::Backlog) => Err(ToolError::InvalidInput(format!(
            "{id} is in the backlog; call task_update with status=active first, then close it"
        ))),
        Ok(status @ (pb::TaskStatus::Done | pb::TaskStatus::Cancelled)) => {
            Err(ToolError::InvalidInput(format!(
                "{id} is already {}; to change its report, commits, or other metadata, call task_update without status",
                vocabulary::status_label(status as i32)
            )))
        }
        Ok(pb::TaskStatus::Unspecified) | Err(_) => {
            Err(ToolError::UnexpectedResponse("unknown task status"))
        }
    }
}

/// While closing, report and commits go to the close request instead.
fn metadata_edit(
    id: &str,
    parameters: &Parameters,
    closing: bool,
) -> Result<Option<pb::UpdateTaskRequest>, ToolError> {
    let collection = |values: &Vec<String>| pb::StringCollectionEdit {
        operation: Some(if values.is_empty() {
            pb::string_collection_edit::Operation::Clear(pb::ClearField {})
        } else {
            pb::string_collection_edit::Operation::Replace(pb::StringValues {
                values: values.clone(),
            })
        }),
    };
    let blocked_by = parameters
        .blocked_by
        .as_deref()
        .map(vocabulary::task_ids)
        .transpose()?;
    let request = pb::UpdateTaskRequest {
        id: id.to_string(),
        content: parameters.title.clone().map(|title| pb::TaskContentEdit {
            content: Some(pb::task_content_edit::Content::Title(title)),
        }),
        blocked_by: blocked_by.as_ref().map(collection),
        effort: parameters.effort.map(|effort| pb::EffortEdit {
            operation: Some(match effort.tier() {
                Some(tier) => pb::effort_edit::Operation::Set(tier.effort() as i32),
                None => pb::effort_edit::Operation::Clear(pb::ClearField {}),
            }),
        }),
        tags: parameters.tags.as_ref().map(collection),
        priority: parameters.priority.map(|priority| pb::PriorityEdit {
            operation: Some(match priority.tier() {
                Some(tier) => pb::priority_edit::Operation::Set(tier.priority() as i32),
                None => pb::priority_edit::Operation::Clear(pb::ClearField {}),
            }),
        }),
        report: parameters.report.clone().filter(|_| !closing),
        commits: parameters
            .commits
            .clone()
            .filter(|_| !closing)
            .into_iter()
            .collect(),
        expected_revision: None,
        group: parameters
            .group
            .as_deref()
            .map(|group| pb::StringPatchField {
                operation: Some(if group.trim().is_empty() {
                    pb::string_patch_field::Operation::Clear(pb::ClearField {})
                } else {
                    pb::string_patch_field::Operation::Set(group.to_string())
                }),
            }),
        fold_choice: parameters.followup.map(vocabulary::fold_choice),
        request_id: Some(
            pwf_client::generate_request_id()
                .map_err(|error| ToolError::InvalidInput(error.to_string()))?
                .into_inner(),
        ),
    };
    let changes_metadata = request.content.is_some()
        || request.blocked_by.is_some()
        || request.effort.is_some()
        || request.tags.is_some()
        || request.priority.is_some()
        || request.report.is_some()
        || !request.commits.is_empty()
        || request.group.is_some()
        || request.fold_choice.is_some();
    Ok(changes_metadata.then_some(request))
}

/// Reopening a closed task removes its completion data; the agent asked for exactly that.
struct AcceptReopening;

impl ConfirmationPrompt for AcceptReopening {
    type Error = Infallible;

    fn confirm(
        &self,
        _confirmation: &Confirmation,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send {
        std::future::ready(Ok(true))
    }
}

async fn activate(
    client: &PwfClient,
    id: String,
) -> Result<Option<pb::TaskMutationSummary>, ToolError> {
    let result = client
        .task()
        .activate_task(pb::ActivateTaskStart { id }, AcceptReopening)
        .await
        .map_err(|error| match error {
            ConfirmedRequestError::Operation(status) => ToolError::Client(status.into()),
            ConfirmedRequestError::Unanswered(status) => {
                ToolError::Client(pwf_client::ClientError::Unanswered(status))
            }
            ConfirmedRequestError::OutcomeUnknown(status) => ToolError::OutcomeUnknown(status),
            ConfirmedRequestError::Protocol(message) => ToolError::UnexpectedResponse(message),
            ConfirmedRequestError::Prompt(never) => match never {},
        })?;
    match result.outcome {
        Some(
            pb::activate_task_result::Outcome::Activated(pb::ActivatedTask { task })
            | pb::activate_task_result::Outcome::AlreadyActive(pb::AlreadyActiveTask { task }),
        ) => Ok(task),
        Some(pb::activate_task_result::Outcome::Aborted(_)) | None => {
            Err(ToolError::UnexpectedResponse("activation aborted"))
        }
    }
}
