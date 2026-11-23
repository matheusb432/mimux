//! Explicit protobuf mappings for session operations.

use std::time::Duration;

use pwf_models::{
    session::{
        Agent, AgentAccountName, AgentModel, AgentSelection, PushedPrompt, SessionEffort,
        SessionLaunchContext, SessionTaskIds, options::SessionChoices,
    },
    task::TaskId,
};
use tonic::Status;

use super::{invalid, parse, required, task};
use crate::{pb, task::session};

/// The wire's unspecified enum value names no agent or effort.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("the value is unspecified")]
pub struct UnspecifiedValueError;

impl From<Agent> for pb::Agent {
    fn from(agent: Agent) -> Self {
        match agent {
            Agent::Claude => Self::Claude,
            Agent::Codex => Self::Codex,
        }
    }
}

impl TryFrom<pb::Agent> for Agent {
    type Error = UnspecifiedValueError;

    fn try_from(agent: pb::Agent) -> Result<Self, Self::Error> {
        match agent {
            pb::Agent::Claude => Ok(Self::Claude),
            pb::Agent::Codex => Ok(Self::Codex),
            pb::Agent::Unspecified => Err(UnspecifiedValueError),
        }
    }
}

impl From<SessionEffort> for pb::SessionEffort {
    fn from(effort: SessionEffort) -> Self {
        match effort {
            SessionEffort::Low => Self::Low,
            SessionEffort::Medium => Self::Medium,
            SessionEffort::High => Self::High,
            SessionEffort::XHigh => Self::Xhigh,
            SessionEffort::Max => Self::Max,
        }
    }
}

impl TryFrom<pb::SessionEffort> for SessionEffort {
    type Error = UnspecifiedValueError;

    fn try_from(effort: pb::SessionEffort) -> Result<Self, Self::Error> {
        match effort {
            pb::SessionEffort::Low => Ok(Self::Low),
            pb::SessionEffort::Medium => Ok(Self::Medium),
            pb::SessionEffort::High => Ok(Self::High),
            pb::SessionEffort::Xhigh => Ok(Self::XHigh),
            pb::SessionEffort::Max => Ok(Self::Max),
            pb::SessionEffort::Unspecified => Err(UnspecifiedValueError),
        }
    }
}

impl TryFrom<pb::PlanSessionRequest> for session::PlanSession {
    type Error = Status;

    fn try_from(request: pb::PlanSessionRequest) -> Result<Self, Self::Error> {
        required("session", request.session)?.try_into()
    }
}

impl TryFrom<pb::DispatchSessionStart> for session::PlanSession {
    type Error = Status;

    fn try_from(start: pb::DispatchSessionStart) -> Result<Self, Self::Error> {
        required("session", start.session)?.try_into()
    }
}

impl pb::SessionRequest {
    /// The request that starts `task_ids` with `choices`.
    #[must_use]
    pub fn from_choices(task_ids: &SessionTaskIds, choices: &SessionChoices) -> Self {
        let selection = choices.agent.as_ref();
        Self {
            task_ids: task_ids.iter().map(ToString::to_string).collect(),
            pushed_prompt: choices.pushed_prompt.as_ref().map(ToString::to_string),
            snippet_ids: choices.snippets.iter().map(ToString::to_string).collect(),
            agent: selection.map_or(pb::Agent::Unspecified, |selection| selection.agent.into())
                as i32,
            account: selection
                .and_then(|selection| selection.account.as_ref())
                .map(ToString::to_string),
            model_override: choices.model.as_ref().map(ToString::to_string),
            effort: choices
                .effort
                .map_or(pb::SessionEffort::Unspecified, Into::into) as i32,
        }
    }
}

impl TryFrom<pb::SessionRequest> for session::PlanSession {
    type Error = Status;

    fn try_from(request: pb::SessionRequest) -> Result<Self, Self::Error> {
        let agent = pb::Agent::try_from(request.agent)
            .map_err(|_| invalid("agent", "unknown value"))?
            .try_into()
            .ok();
        let account = request
            .account
            .as_deref()
            .map(|account| parse::<AgentAccountName>("account", account))
            .transpose()?;
        let agent = match (agent, account) {
            (Some(agent), account) => Some(AgentSelection { agent, account }),
            (None, None) => None,
            (None, Some(_)) => return Err(invalid("account", "requires an explicit agent")),
        };
        Ok(Self {
            task_ids: request_task_ids(&request.task_ids)?,
            snippet_ids: request
                .snippet_ids
                .iter()
                .map(|id| parse("snippet_ids", id))
                .collect::<Result<_, _>>()?,
            pushed_prompt: request
                .pushed_prompt
                .map(PushedPrompt::try_new)
                .transpose()
                .map_err(|error| invalid("pushed_prompt", error))?,
            agent,
            model_override: request
                .model_override
                .as_deref()
                .map(|model| parse::<AgentModel>("model_override", model))
                .transpose()?,
            effort: pb::SessionEffort::try_from(request.effort)
                .map_err(|_| invalid("effort", "unknown value"))?
                .try_into()
                .ok(),
        })
    }
}

impl From<session::DryRunSession> for pb::PlanSessionResponse {
    fn from(session: session::DryRunSession) -> Self {
        Self {
            plan: Some(session_plan(session.plan)),
            warnings: session.warnings.into_iter().map(session_warning).collect(),
        }
    }
}

impl From<session::SessionDispatchPreflight> for pb::SessionDispatchPreflight {
    fn from(preflight: session::SessionDispatchPreflight) -> Self {
        let session::SessionDispatchPreflight {
            resolved_agent: agent,
            worktree,
            confirmation,
            warnings,
        } = preflight;
        Self {
            confirmation: Some(pb::DispatchConfirmation {
                tasks: confirmation
                    .tasks
                    .into_iter()
                    .map(|task| pb::SessionTaskHeading {
                        id: task.id.to_string(),
                        title: task.heading.to_string(),
                    })
                    .collect(),
                created: confirmation.created.as_ref().map(ToString::to_string),
                has_pushed_prompt: confirmation.has_pushed_prompt,
                snippets: confirmation
                    .snippets
                    .into_iter()
                    .map(|snippet| pb::SessionSnippetSummary {
                        id: snippet.id.to_string(),
                        description: snippet.description,
                    })
                    .collect(),
                worktree: worktree.as_ref().map(session_worktree),
                resolved_agent: Some(resolved_agent(&agent)),
            }),
            warnings: warnings.into_iter().map(session_warning).collect(),
        }
    }
}

impl From<session::DispatchedSession> for pb::DispatchedSession {
    fn from(session: session::DispatchedSession) -> Self {
        let outcome = match session {
            session::DispatchedSession::Aborted => {
                pb::dispatched_session::Outcome::Aborted(pb::AbortedSession {})
            }
            session::DispatchedSession::InlineLaunch {
                launch,
                launch_context,
                setup,
            } => pb::dispatched_session::Outcome::InlineLaunch(pb::InlineLaunch {
                launch: Some(agent_launch(*launch)),
                environment: [(
                    SessionLaunchContext::ENVIRONMENT_VARIABLE.to_string(),
                    launch_context.to_string(),
                )]
                .into(),
                setup: setup.as_ref().map(ToString::to_string),
            }),
        };
        Self {
            outcome: Some(outcome),
        }
    }
}

fn session_plan(plan: session::SessionPlan) -> pb::SessionPlan {
    let session::SessionPlan { launch, worktree } = plan;
    pb::SessionPlan {
        launch: Some(agent_launch(launch)),
        worktree: worktree.as_ref().map(session_worktree),
    }
}

fn agent_launch(launch: session::AgentLaunch) -> pb::AgentLaunch {
    pb::AgentLaunch {
        resolved_agent: Some(resolved_agent(&launch.resolved_agent)),
        task_ids: task_id_values(&launch.task_ids),
        title: launch.title.into_inner(),
        project_path: launch.project_path.into_inner(),
        prompt: launch.prompt.into_inner(),
    }
}

fn resolved_agent(resolved: &session::ResolvedAgent) -> pb::ResolvedAgent {
    pb::ResolvedAgent {
        agent: agent_value(resolved.agent),
        account: resolved
            .account
            .as_ref()
            .map(|account| account.name.to_string()),
        model: resolved.model.as_ref().map(ToString::to_string),
        effort: effort_value(resolved.effort),
        program: resolved.program().to_string(),
    }
}

fn session_worktree(worktree: &session::PlannedWorktree) -> pb::SessionWorktree {
    pb::SessionWorktree {
        path: worktree.path.to_string_lossy().into_owned(),
        branch: worktree.branch.to_string(),
        exists: worktree.exists,
        setup: worktree.setup.as_ref().map(ToString::to_string),
        checkout: worktree.checkout.to_string_lossy().into_owned(),
    }
}

impl TryFrom<pb::GetSessionSetupRequest> for session::GetSessionSetup {
    type Error = Status;

    fn try_from(request: pb::GetSessionSetupRequest) -> Result<Self, Self::Error> {
        Ok(Self {
            task_id: parse::<TaskId>("task_id", &request.task_id)?,
            wait: Duration::from_secs(u64::from(request.wait_seconds)),
        })
    }
}

impl TryFrom<pb::ReportSessionSetupStartedRequest> for session::ReportSessionSetupStarted {
    type Error = Status;

    fn try_from(request: pb::ReportSessionSetupStartedRequest) -> Result<Self, Self::Error> {
        let log_path = std::path::PathBuf::from(request.log_path);
        if !log_path.is_absolute() {
            return Err(invalid("log_path", "must be an absolute path"));
        }
        Ok(Self {
            task_ids: request_task_ids(&request.task_ids)?,
            log_path,
        })
    }
}

impl From<session::SessionSetupStart> for pb::ReportSessionSetupStartedResponse {
    fn from(start: session::SessionSetupStart) -> Self {
        let outcome = match start {
            session::SessionSetupStart::Started { setup_id } => {
                pb::report_session_setup_started_response::Outcome::Started(
                    pb::SessionSetupStarted {
                        setup_id: setup_id.to_string(),
                    },
                )
            }
            session::SessionSetupStart::AlreadyRunning { log_path } => {
                pb::report_session_setup_started_response::Outcome::AlreadyRunning(
                    pb::SessionSetupAlreadyRunning {
                        log_path: log_path.to_string_lossy().into_owned(),
                    },
                )
            }
        };
        Self {
            outcome: Some(outcome),
        }
    }
}

impl TryFrom<pb::ReportSessionSetupFinishedRequest> for session::ReportSessionSetupFinished {
    type Error = Status;

    fn try_from(request: pb::ReportSessionSetupFinishedRequest) -> Result<Self, Self::Error> {
        use pb::report_session_setup_finished_request::Outcome;

        let outcome = match request.outcome {
            Some(Outcome::Succeeded(_)) => session::SessionSetupOutcome::Succeeded,
            Some(Outcome::Failed(failed)) => session::SessionSetupOutcome::Failed {
                exit_code: failed.exit_code,
            },
            None => return Err(invalid("outcome", "must be succeeded or failed")),
        };
        Ok(Self {
            task_ids: request_task_ids(&request.task_ids)?,
            setup_id: parse("setup_id", &request.setup_id)?,
            outcome,
        })
    }
}

impl From<session::SessionSetup> for pb::SessionSetup {
    fn from(setup: session::SessionSetup) -> Self {
        let state = match setup.status {
            session::SessionSetupStatus::Running => {
                pb::session_setup::State::Running(pb::SessionSetupRunning {})
            }
            session::SessionSetupStatus::Succeeded => {
                pb::session_setup::State::Succeeded(pb::SessionSetupSucceeded {})
            }
            session::SessionSetupStatus::Failed { exit_code } => {
                pb::session_setup::State::Failed(pb::SessionSetupFailed { exit_code })
            }
            session::SessionSetupStatus::Abandoned => {
                pb::session_setup::State::Abandoned(pb::SessionSetupAbandoned {})
            }
        };
        Self {
            log_path: setup.log_path.to_string_lossy().into_owned(),
            started_at: setup.started_at.to_string(),
            state: Some(state),
        }
    }
}

fn request_task_ids(task_ids: &[String]) -> Result<SessionTaskIds, Status> {
    let parsed = task_ids
        .iter()
        .map(|task_id| parse::<TaskId>("task_ids", task_id))
        .collect::<Result<Vec<_>, _>>()?;
    SessionTaskIds::try_new(parsed).map_err(|error| invalid("task_ids", error))
}

fn task_id_values(task_ids: &SessionTaskIds) -> Vec<String> {
    task_ids.iter().map(ToString::to_string).collect()
}

fn session_warning(warning: session::SessionWarning) -> pb::SessionWarning {
    let value = match warning {
        session::SessionWarning::BlockedBy(value) => {
            pb::session_warning::Value::BlockedBy(task::blocked_by_status(value))
        }
        session::SessionWarning::BlockedByMetadata(value) => {
            pb::session_warning::Value::BlockedByMetadata(task::blocked_by_issue(value))
        }
        session::SessionWarning::Claimed(claim) => {
            pb::session_warning::Value::Claimed(claim.into())
        }
    };
    pb::SessionWarning { value: Some(value) }
}

pub(super) fn agent_value(agent: Agent) -> i32 {
    pb::Agent::from(agent) as i32
}

pub(super) fn effort_value(effort: SessionEffort) -> i32 {
    pb::SessionEffort::from(effort) as i32
}

#[cfg(test)]
mod tests {
    use tonic::Code;

    use super::*;

    fn request(task_ids: &[&str]) -> pb::SessionRequest {
        pb::SessionRequest {
            task_ids: task_ids.iter().map(ToString::to_string).collect(),
            pushed_prompt: None,
            snippet_ids: Vec::new(),
            agent: pb::Agent::Codex as i32,
            account: None,
            model_override: None,
            effort: pb::SessionEffort::High as i32,
        }
    }

    fn plan_session_request(request: pb::SessionRequest) -> Result<session::PlanSession, Status> {
        pb::PlanSessionRequest {
            session: Some(request),
        }
        .try_into()
    }

    #[test]
    fn choices_reach_the_planned_session_as_given_and_absent_ones_stay_absent() {
        let task_ids =
            SessionTaskIds::try_new(["FOO-0002".parse().unwrap(), "FOO-0001".parse().unwrap()])
                .unwrap();
        let choices = SessionChoices {
            agent: Some("claude:alt".parse().unwrap()),
            model: Some("opus".parse().unwrap()),
            effort: Some(SessionEffort::Max),
            snippets: vec!["w".parse().unwrap(), "g".parse().unwrap()],
            pushed_prompt: Some("fix it first".parse().unwrap()),
        };

        let planned =
            plan_session_request(pb::SessionRequest::from_choices(&task_ids, &choices)).unwrap();
        let bare = plan_session_request(pb::SessionRequest::from_choices(
            &task_ids,
            &SessionChoices::default(),
        ))
        .unwrap();

        assert_eq!(planned.task_ids, task_ids);
        assert_eq!(planned.agent, choices.agent);
        assert_eq!(planned.model_override, choices.model);
        assert_eq!(planned.effort, choices.effort);
        assert_eq!(planned.snippet_ids, choices.snippets);
        assert_eq!(planned.pushed_prompt, choices.pushed_prompt);
        assert_eq!(
            (
                bare.agent,
                bare.model_override,
                bare.effort,
                bare.snippet_ids,
                bare.pushed_prompt
            ),
            (None, None, None, Vec::new(), None)
        );
    }

    #[test]
    fn both_session_rpcs_require_the_shared_request() {
        let plan = session::PlanSession::try_from(pb::PlanSessionRequest::default());
        let dispatch = session::PlanSession::try_from(pb::DispatchSessionStart::default());
        assert_eq!(plan.unwrap_err().code(), Code::InvalidArgument);
        assert_eq!(dispatch.unwrap_err().code(), Code::InvalidArgument);
    }

    #[test]
    fn request_mapping_preserves_omitted_defaults_and_rejects_unknown_selections() {
        let mut input = request(&["foo1"]);
        input.agent = pb::Agent::Unspecified as i32;
        input.effort = pb::SessionEffort::Unspecified as i32;
        let mapped = plan_session_request(input.clone()).unwrap();
        assert_eq!(mapped.agent, None);
        assert_eq!(mapped.effort, None);
        assert_eq!(mapped.model_override, None);
        input.model_override = Some(" default ".to_string());
        assert_eq!(
            plan_session_request(input.clone()).unwrap_err().code(),
            Code::InvalidArgument
        );
        input.model_override = None;
        input.account = Some("alt".to_string());
        assert_eq!(
            plan_session_request(input.clone()).unwrap_err().code(),
            Code::InvalidArgument
        );
        input.agent = pb::Agent::Claude as i32;
        let mapped = plan_session_request(input.clone()).unwrap();
        assert_eq!(
            mapped.agent.map(|agent| agent.to_string()).as_deref(),
            Some("claude:alt")
        );
        input.account = Some("a b".to_string());
        assert_eq!(
            plan_session_request(input.clone()).unwrap_err().code(),
            Code::InvalidArgument
        );
        input.account = None;
        input.agent = 99;
        assert_eq!(
            plan_session_request(input.clone()).unwrap_err().code(),
            Code::InvalidArgument
        );
        input.agent = pb::Agent::Claude as i32;
        input.effort = 99;
        assert_eq!(
            plan_session_request(input.clone()).unwrap_err().code(),
            Code::InvalidArgument
        );
        input.effort = pb::SessionEffort::High as i32;
        input.model_override = Some("model\nname".to_string());
        assert_eq!(
            plan_session_request(input).unwrap_err().code(),
            Code::InvalidArgument
        );
    }

    #[test]
    fn request_mapping_preserves_multi_task_input_order() {
        let mapped = plan_session_request(request(&["foo23", "foo15"])).unwrap();

        assert_eq!(
            mapped
                .task_ids
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>(),
            ["FOO-0023", "FOO-0015"]
        );
        assert_eq!(mapped.task_ids.identity().as_ref(), "foo15,foo23");
    }

    #[test]
    fn setup_reports_require_absolute_logs_a_setup_id_and_an_outcome() {
        use pb::report_session_setup_finished_request::Outcome;

        let started =
            session::ReportSessionSetupStarted::try_from(pb::ReportSessionSetupStartedRequest {
                task_ids: vec!["foo1".to_string()],
                log_path: "/state/foo1.log".to_string(),
            })
            .unwrap();
        assert_eq!(started.log_path, std::path::Path::new("/state/foo1.log"));
        let relative =
            session::ReportSessionSetupStarted::try_from(pb::ReportSessionSetupStartedRequest {
                task_ids: vec!["foo1".to_string()],
                log_path: "foo1.log".to_string(),
            });
        assert_eq!(relative.unwrap_err().code(), Code::InvalidArgument);

        let finished = |setup_id: &str, outcome| {
            session::ReportSessionSetupFinished::try_from(pb::ReportSessionSetupFinishedRequest {
                task_ids: vec!["foo1".to_string()],
                setup_id: setup_id.to_string(),
                outcome,
            })
            .map(|report| report.outcome)
            .map_err(|error| error.code())
        };
        assert_eq!(
            finished(
                "setup-1",
                Some(Outcome::Failed(pb::SessionSetupFailed {
                    exit_code: Some(3)
                }))
            ),
            Ok(session::SessionSetupOutcome::Failed { exit_code: Some(3) })
        );
        assert_eq!(
            finished(
                "setup-1",
                Some(Outcome::Succeeded(pb::SessionSetupSucceeded {}))
            ),
            Ok(session::SessionSetupOutcome::Succeeded)
        );
        assert_eq!(finished("setup-1", None), Err(Code::InvalidArgument));
        assert_eq!(
            finished("", Some(Outcome::Succeeded(pb::SessionSetupSucceeded {}))),
            Err(Code::InvalidArgument)
        );
    }

    #[test]
    fn request_mapping_rejects_invalid_collections() {
        let cases = [
            request(&[]),
            request(&["foo1", "foo1"]),
            request(&["foo1", "bar2"]),
            request(&[
                "foo1", "foo2", "foo3", "foo4", "foo5", "foo6", "foo7", "foo8", "foo9",
            ]),
        ];

        for request in cases {
            let error = plan_session_request(request).unwrap_err();
            assert_eq!(error.code(), Code::InvalidArgument);
        }
    }
}
