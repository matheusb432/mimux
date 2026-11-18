use pwf_client::pb::{
    self, BlockedByResolutionKind, BlockedByStatus, PlanSessionResponse, SessionWarning,
    session_warning,
};
use pwf_models::session::{Agent, SessionEffort, SessionIdentity};

use crate::render::task_status_name;

pub(in crate::task) fn render_session_aborted(identity: &SessionIdentity) -> String {
    format!("# session {identity}: aborted\nnothing dispatched.\n")
}

pub(in crate::task) fn render_dry_run(
    outcome: &PlanSessionResponse,
    identity: &SessionIdentity,
    command: &str,
) -> anyhow::Result<String> {
    let plan = outcome
        .plan
        .as_ref()
        .ok_or_else(|| anyhow::anyhow!("pwf-server returned a dry run without a plan"))?;
    let launch = plan
        .launch
        .as_ref()
        .ok_or_else(|| anyhow::anyhow!("pwf-server returned a dry run without a launch"))?;
    let resolved = launch
        .resolved_agent
        .as_ref()
        .ok_or_else(|| anyhow::anyhow!("pwf-server returned a dry run without an agent"))?;
    let task_details = if launch.task_ids.len() > 1 {
        format!(
            "tasks: {}\nthread: {}",
            launch.task_ids.join(", "),
            launch.title
        )
    } else {
        format!("task: {}", launch.title)
    };
    let worktree = plan.worktree.as_ref().map_or_else(String::new, |worktree| {
        let setup = worktree
            .setup
            .as_ref()
            .map_or_else(String::new, |setup| format!("setup: {setup}\n"));
        format!("worktree: {}\n{setup}", worktree_summary(worktree))
    });
    let account = resolved
        .account
        .as_ref()
        .map_or_else(String::new, |account| format!("account: {account}\n"));
    Ok(format!(
        "# session {} - dry run\n\
{}\n\
agent: {}\n\
{account}\
model: {}\n\
effort: {}\n\
project_path: {}\n\
{worktree}\
command: {}\n\
nothing dispatched.\n",
        identity,
        task_details,
        agent_name(resolved.agent),
        resolved.model.as_deref().unwrap_or("agent configuration"),
        effort_name(resolved.effort),
        launch.project_path,
        command,
    ))
}

/// Shows where a session worktree lives, its branch, and whether dispatch creates it.
pub(super) fn worktree_summary(worktree: &pwf_client::pb::SessionWorktree) -> String {
    format!(
        "{} (branch {}, {})",
        worktree.path,
        worktree.branch,
        if worktree.exists { "existing" } else { "new" }
    )
}

/// Names an agent as `--agent` spells it; a value the server should not send reads `unspecified`.
pub(super) fn agent_name(value: i32) -> &'static str {
    pb::Agent::try_from(value)
        .ok()
        .and_then(|agent| Agent::try_from(agent).ok())
        .map_or("unspecified", Agent::as_str)
}

/// Names an effort as `--effort` spells it; a value the server should not send reads `unspecified`.
pub(super) fn effort_name(value: i32) -> &'static str {
    pb::SessionEffort::try_from(value)
        .ok()
        .and_then(|effort| SessionEffort::try_from(effort).ok())
        .map_or("unspecified", SessionEffort::as_str)
}

pub(in crate::task) fn render_missing_program(program: &str) -> String {
    format!(
        "note: {program} not found on PATH from here; the agent will surface the error if it can't run."
    )
}

pub(in crate::task) fn render_session_warnings(warnings: &[SessionWarning]) -> Option<String> {
    let (claims, blockers): (Vec<_>, Vec<_>) = warnings
        .iter()
        .partition(|warning| matches!(warning.value, Some(session_warning::Value::Claimed(_))));
    let mut blocks = Vec::new();
    if !blockers.is_empty() {
        let mut lines = vec!["warning: blocked_by information for this session:".to_string()];
        for warning in blockers {
            let line = match warning.value.as_ref() {
                Some(session_warning::Value::BlockedBy(blocked_by)) => {
                    render_blocked_by_warning(blocked_by)
                }
                Some(session_warning::Value::BlockedByMetadata(issue)) => format!(
                    "  - Malformed blocked_by metadata {:?} in {}: {}",
                    issue.raw, issue.path, issue.reason
                ),
                Some(session_warning::Value::Claimed(_)) | None => {
                    "  - unavailable blocker diagnostic".to_string()
                }
            };
            lines.push(line);
        }
        lines.push(
            "session will continue; resolve active or cancelled blockers first when they still apply."
                .to_string(),
        );
        blocks.push(lines.join("\n"));
    }
    if !claims.is_empty() {
        let mut lines = vec!["warning: an agent is already running these tasks:".to_string()];
        for warning in claims {
            if let Some(session_warning::Value::Claimed(claim)) = warning.value.as_ref() {
                lines.push(format!(
                    "  - {} by {} since {}",
                    claim.task_id,
                    super::claim_label(claim),
                    claim.claimed_at
                ));
            }
        }
        lines.push("session will continue; the new agent takes over these claims.".to_string());
        blocks.push(lines.join("\n"));
    }
    (!blocks.is_empty()).then(|| blocks.join("\n"))
}

fn render_blocked_by_warning(blocked_by: &BlockedByStatus) -> String {
    let title = blocked_by
        .title
        .as_deref()
        .map_or_default(|title| format!(": {title}"));
    match BlockedByResolutionKind::try_from(blocked_by.resolution).ok() {
        Some(BlockedByResolutionKind::Found) => format!(
            "  - {} ({}){title}",
            blocked_by.id,
            blocked_by.status.map_or("unspecified", task_status_name)
        ),
        Some(BlockedByResolutionKind::Missing) => {
            format!("  - {} (missing; ignored as a blocker)", blocked_by.id)
        }
        Some(BlockedByResolutionKind::Unavailable) => format!(
            "  - {} (unavailable: {})",
            blocked_by.id,
            blocked_by
                .reason
                .as_deref()
                .unwrap_or("unknown")
                .replace(['\r', '\n'], " ")
        ),
        Some(BlockedByResolutionKind::Unspecified) | None => {
            format!("  - {} (unavailable: invalid status)", blocked_by.id)
        }
    }
}

#[cfg(test)]
mod tests {
    use pwf_client::pb::{AgentLaunch, BlockedByIssue, ResolvedAgent, SessionPlan, TaskStatus};
    use pwf_models::session::SessionTaskIds;

    use super::*;

    #[test]
    fn dry_run_renders_reasoning_effort_and_the_given_command() {
        let outcome = PlanSessionResponse {
            plan: Some(SessionPlan {
                launch: Some(AgentLaunch {
                    resolved_agent: Some(ResolvedAgent {
                        agent: pb::Agent::Codex as i32,
                        account: None,
                        model: None,
                        effort: pb::SessionEffort::High as i32,
                        program: "codex".to_string(),
                    }),
                    task_ids: vec!["FOO-0001".to_string()],
                    title: "FOO-0001 - reason carefully".to_string(),
                    project_path: "/project".to_string(),
                    prompt: "Inspect FOO-0001.".to_string(),
                }),
                worktree: None,
            }),
            warnings: Vec::new(),
        };
        let identity = SessionTaskIds::try_new(["FOO-0001".parse().unwrap()])
            .unwrap()
            .identity();
        let out = render_dry_run(&outcome, &identity, "codex resume").unwrap();
        assert!(out.contains("agent: codex\nmodel: agent configuration"));
        assert!(out.contains("effort: high"));
        assert!(out.contains("project_path: /project"));
        assert!(out.contains("command: codex resume\n"));
    }

    #[test]
    fn agent_and_effort_names_read_as_their_flags_spell_them() {
        assert_eq!(agent_name(pb::Agent::Claude as i32), "claude");
        assert_eq!(agent_name(pb::Agent::Unspecified as i32), "unspecified");
        assert_eq!(agent_name(99), "unspecified");
        assert_eq!(effort_name(pb::SessionEffort::Xhigh as i32), "xhigh");
        assert_eq!(
            effort_name(pb::SessionEffort::Unspecified as i32),
            "unspecified"
        );
    }

    #[test]
    fn renders_all_session_blocker_diagnostics_as_one_informative_block() {
        let warnings = [
            SessionWarning {
                value: Some(session_warning::Value::BlockedBy(BlockedByStatus {
                    id: "AUX-0002".to_string(),
                    title: Some("prepare prior art".to_string()),
                    resolution: BlockedByResolutionKind::Found as i32,
                    status: Some(TaskStatus::Active as i32),
                    reason: None,
                })),
            },
            SessionWarning {
                value: Some(session_warning::Value::BlockedBy(BlockedByStatus {
                    id: "AUX-9999".to_string(),
                    title: None,
                    resolution: BlockedByResolutionKind::Missing as i32,
                    status: None,
                    reason: None,
                })),
            },
            SessionWarning {
                value: Some(session_warning::Value::BlockedByMetadata(BlockedByIssue {
                    path: "/tasks/FOO-0001.md".to_string(),
                    raw: "\"[[AUX-0001]]\"".to_string(),
                    reason: "expected a sequence".to_string(),
                })),
            },
        ];

        let rendered = render_session_warnings(&warnings).unwrap();

        assert_eq!(
            rendered,
            concat!(
                "warning: blocked_by information for this session:\n",
                "  - AUX-0002 (active): prepare prior art\n",
                "  - AUX-9999 (missing; ignored as a blocker)\n",
                "  - Malformed blocked_by metadata \"\\\"[[AUX-0001]]\\\"\" in /tasks/FOO-0001.md: expected a sequence\n",
                "session will continue; resolve active or cancelled blockers first when they still apply."
            )
        );
    }
}
