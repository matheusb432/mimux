use std::{collections::HashMap, fmt::Write as _};

use pwf_client::{
    PwfClient, pb,
    task::{TaskAttachments, TaskDag, TaskDagNode, TaskInspection, TaskInspectionOutcome},
};
use schemars::JsonSchema;
use serde::Deserialize;

use crate::{ToolError, claims::ClaimHolder, vocabulary};

#[derive(Debug, Deserialize, JsonSchema)]
pub(crate) struct Parameters {
    /// Task ID.
    id: String,
    /// Include the Markdown body. Default true.
    body: Option<bool>,
    /// Wait up to 15 s for this session's worktree setup to finish.
    wait_setup: Option<bool>,
}

pub(crate) async fn execute(
    client: &PwfClient,
    claims: &ClaimHolder,
    parameters: Parameters,
) -> Result<String, ToolError> {
    let id = vocabulary::task_id(&parameters.id)?.into_string();
    let tasks = client.task();
    let inspection = tasks
        .get_task_inspection(pb::GetTaskInspectionRequest {
            id: id.clone(),
            include_body: parameters.body.unwrap_or(true),
        })
        .await?;
    let claim = match &inspection.claim {
        Some(claim) => {
            let owner = if claims.holds(inspection.id.as_ref()).await {
                " (this agent)"
            } else {
                ""
            };
            let label = match &claim.claimant.box_name {
                Some(box_name) => format!("{}@{box_name}", claim.claimant.agent),
                None => claim.claimant.agent.to_string(),
            };
            Some(format!("{label} since {}{owner}", claim.claimed_at))
        }
        None => None,
    };
    let setup = tasks
        .get_session_setup(pb::GetSessionSetupRequest {
            task_id: id.clone(),
            wait_seconds: if parameters.wait_setup.unwrap_or(false) {
                SETUP_WAIT_SECONDS
            } else {
                0
            },
        })
        .await?
        .setup
        .map(|setup| setup_line(&setup));
    let live = Live { claim, setup };
    let blocker_statuses = match &inspection.metadata {
        TaskInspectionOutcome::Valid(metadata) if metadata.blocked_by.is_some() => tasks
            .get_task_dag(pb::GetTaskDagRequest {
                id,
                depth: Some(1),
                status: pb::TaskStatusFilter::All as i32,
                mode: pb::TaskDagMode::BlockedBy as i32,
            })
            .await
            .ok()
            .map(|dag| direct_blocker_statuses(&dag)),
        _ => None,
    };
    Ok(render(&inspection, live, blocker_statuses.as_ref()))
}

const SETUP_WAIT_SECONDS: u32 = 15;

fn setup_line(setup: &pb::SessionSetup) -> String {
    let state = match &setup.state {
        Some(pb::session_setup::State::Running(_)) => "running".to_string(),
        Some(pb::session_setup::State::Succeeded(_)) => "ok".to_string(),
        Some(pb::session_setup::State::Failed(failed)) => failed.exit_code.map_or_else(
            || "failed".to_string(),
            |code| format!("failed with exit {code}"),
        ),
        Some(pb::session_setup::State::Abandoned(_)) => "abandoned".to_string(),
        None => "unknown".to_string(),
    };
    format!("{state} (log: {})", setup.log_path)
}

/// Who is working on the task and whether its worktree is ready.
struct Live {
    claim: Option<String>,
    setup: Option<String>,
}

/// Where the task file, its plan, and its documents live, so agents write them in place.
struct Paths<'a> {
    file: &'a str,
    attachments: Option<&'a TaskAttachments>,
}

impl Paths<'_> {
    fn lines(&self) -> [(&'static str, Option<String>); 3] {
        let state = |exists: bool| if exists { "" } else { " (not created)" };
        [
            ("file", Some(self.file.to_string())),
            (
                "plan",
                self.attachments.map(|attachments| {
                    format!(
                        "{}{}",
                        attachments.plan.path.display(),
                        state(attachments.plan.exists)
                    )
                }),
            ),
            (
                "docs",
                self.attachments.map(|attachments| {
                    format!(
                        "{}/{}",
                        attachments.docs.path.display(),
                        state(attachments.docs.exists)
                    )
                }),
            ),
        ]
    }
}

fn direct_blocker_statuses(dag: &TaskDag) -> HashMap<String, &'static str> {
    dag.nodes()
        .iter()
        .filter_map(|node| match node {
            TaskDagNode::Task { id, status, .. } if id != dag.root_id() => {
                Some((id.to_string(), status.as_str()))
            }
            TaskDagNode::Missing { id } => Some((id.to_string(), "missing")),
            TaskDagNode::Unavailable { id } => Some((id.to_string(), "unavailable")),
            _ => None,
        })
        .collect()
}

fn render(
    inspection: &TaskInspection,
    live: Live,
    blocker_statuses: Option<&HashMap<String, &'static str>>,
) -> String {
    let (title, metadata, problem) = match &inspection.metadata {
        TaskInspectionOutcome::Valid(metadata) => (metadata.title.as_ref(), Some(metadata), None),
        TaskInspectionOutcome::Repair {
            title_raw,
            diagnostic,
        } => (title_raw.as_str(), None, Some(diagnostic.clone())),
    };
    let mut output = format!("{} [{}] {title}\n", inspection.id, inspection.status);
    let mut field = |name: &str, value: Option<String>| {
        if let Some(value) = value {
            let _ = writeln!(output, "{name}: {value}");
        }
    };
    field("metadata", problem);
    field("claimed_by", live.claim);
    field("setup", live.setup);
    if let Some(task) = metadata {
        field(
            "priority",
            task.priority.map(|priority| priority.to_string()),
        );
        field("effort", task.effort.map(|effort| effort.to_string()));
        field("tags", task.tags.as_ref().map(|tags| join(tags.iter())));
        field(
            "blocked_by",
            task.blocked_by.as_ref().map(|blocked_by| {
                join(blocked_by.iter().map(|id| {
                    let status = blocker_statuses
                        .and_then(|statuses| statuses.get(id.as_ref()).copied())
                        .unwrap_or("status unavailable");
                    format!("{id} {status}")
                }))
            }),
        );
    }
    field("group", inspection.group.as_ref().map(ToString::to_string));
    field(
        "fold",
        inspection.fold_choice.map(|choice| choice.to_string()),
    );
    if let Some(task) = metadata {
        field("commits", task.commits.as_ref().map(ToString::to_string));
        field("created", task.created_at.as_ref().map(ToString::to_string));
        field(
            "completed",
            task.completed_at.as_ref().map(ToString::to_string),
        );
    }
    let file = inspection.locator.to_string();
    for (name, value) in (Paths {
        file: &file,
        attachments: inspection.attachments.as_ref(),
    })
    .lines()
    {
        field(name, value);
    }
    if let Some(body) = &inspection.body {
        push_body(&mut output, body.as_str());
    }
    output
}

fn push_body(output: &mut String, body: &str) {
    if !body.trim().is_empty() {
        output.push('\n');
        output.push_str(body.trim_end());
        output.push('\n');
    }
}

fn join(values: impl Iterator<Item = impl ToString>) -> String {
    values
        .map(|value| value.to_string())
        .collect::<Vec<_>>()
        .join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_paths_and_live_fields_when_metadata_needs_repair() {
        let inspection = TaskInspection::try_from(pb::GetTaskInspectionResponse {
            inspection: Some(pb::TaskInspection {
                id: "PWF-0002".to_string(),
                status: pb::TaskStatus::Active as i32,
                body: Some("Body\n".to_string()),
                locator: "/tasks/PWF-0002.md".to_string(),
                revision: "a".repeat(64),
                attachments: Some(pb::TaskAttachments {
                    plan_path: "/tasks/PWF-0002.plan.md".to_string(),
                    plan_exists: true,
                    docs_path: "/tasks/PWF-0002".to_string(),
                    docs_exists: false,
                }),
                group: Some("release".to_string()),
                fold_choice: Some(pb::TaskFoldChoice::Followup as i32),
                metadata: Some(pb::task_inspection::Metadata::Repair(
                    pb::TaskMetadataRepair {
                        title_raw: "Ship".to_string(),
                        diagnostic: "invalid priority".to_string(),
                    },
                )),
            }),
            claim: None,
        })
        .unwrap();
        assert_eq!(
            render(
                &inspection,
                Live {
                    claim: Some("codex since today (this agent)".to_string()),
                    setup: Some("ok (log: /setup.log)".to_string()),
                },
                None,
            ),
            "PWF-0002 [active] Ship\nmetadata: invalid priority\n\
             claimed_by: codex since today (this agent)\nsetup: ok (log: /setup.log)\n\
             group: release\nfold: followup\nfile: /tasks/PWF-0002.md\n\
             plan: /tasks/PWF-0002.plan.md\ndocs: /tasks/PWF-0002/ (not created)\n\nBody\n"
        );
    }
}
