//! The dispatcher's reads: the open tasks it lists, and the plan of what Enter would start.

use std::path::PathBuf;

use anyhow::{Context as _, Result};
use pwf_client::{PwfClient, pb};

use super::picker::{PlanOutcome, PlanWarning};
use crate::{
    backend::{OPERATION_TIMEOUT, OpenTasks, describe_error, load_open_tasks},
    browser::ProjectScope,
};

/// Lists the open tasks of the project containing `directory`, or else of the default scope.
pub(super) async fn load(directory: PathBuf) -> Result<OpenTasks, String> {
    let listed = tokio::time::timeout(OPERATION_TIMEOUT, async {
        let client = connect().await?;
        load_open_tasks(&client, ProjectScope::Directory(directory)).await
    })
    .await
    .map_err(|_| "Listing the open tasks timed out.".to_string())?;
    listed.map_err(|error| describe_error(&error))
}

/// Plans `request` as `pwf session --dry-run` would, keeping only its warnings.
pub(super) async fn plan(request: pb::SessionRequest) -> PlanOutcome {
    let planned = tokio::time::timeout(OPERATION_TIMEOUT, async {
        let client = connect().await?;
        let response = client
            .task()
            .plan_session(pb::PlanSessionRequest {
                session: Some(request),
            })
            .await?;
        anyhow::Ok(response.warnings)
    })
    .await;
    match planned {
        Ok(Ok(warnings)) => PlanOutcome::Ready(warnings.into_iter().filter_map(warning).collect()),
        Ok(Err(error)) => PlanOutcome::Failed(describe_error(&error)),
        Err(_) => PlanOutcome::Failed("Planning timed out.".into()),
    }
}

async fn connect() -> Result<PwfClient> {
    PwfClient::connect_local()
        .await
        .context("Cannot connect to pwf-server. Run `pwf doctor`.")
}

fn warning(warning: pb::SessionWarning) -> Option<PlanWarning> {
    Some(match warning.value? {
        pb::session_warning::Value::BlockedBy(blocker) => {
            let state = match pb::BlockedByResolutionKind::try_from(blocker.resolution) {
                Ok(pb::BlockedByResolutionKind::Found) => blocker
                    .status
                    .map_or("unspecified", task_status_name)
                    .to_string(),
                Ok(pb::BlockedByResolutionKind::Missing) => {
                    "missing; ignored as a blocker".to_string()
                }
                Ok(pb::BlockedByResolutionKind::Unavailable) => format!(
                    "unavailable: {}",
                    blocker
                        .reason
                        .as_deref()
                        .unwrap_or("unknown")
                        .replace(['\r', '\n'], " ")
                ),
                Ok(pb::BlockedByResolutionKind::Unspecified) | Err(_) => {
                    "unavailable: invalid status".to_string()
                }
            };
            PlanWarning::Blocker {
                id: blocker.id,
                state,
                title: blocker.title,
            }
        }
        pb::session_warning::Value::BlockedByMetadata(issue) => PlanWarning::MalformedBlockers {
            path: issue.path,
            reason: issue.reason,
        },
        pb::session_warning::Value::Claimed(claim) => PlanWarning::Claimed {
            claimant: match claim.box_name {
                Some(box_name) => format!("{}@{box_name}", claim.agent),
                None => claim.agent,
            },
            task_id: claim.task_id,
        },
    })
}

fn task_status_name(value: i32) -> &'static str {
    match pb::TaskStatus::try_from(value) {
        Ok(pb::TaskStatus::Active) => "active",
        Ok(pb::TaskStatus::Done) => "done",
        Ok(pb::TaskStatus::Backlog) => "backlog",
        Ok(pb::TaskStatus::Cancelled) => "cancelled",
        Ok(pb::TaskStatus::Unspecified) | Err(_) => "unspecified",
    }
}
