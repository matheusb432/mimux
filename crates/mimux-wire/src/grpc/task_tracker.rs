use mimux_models::{
    agents::{AgentHarness, AgentTaskId},
    task_session::{
        AgentAccountName, AgentChoice, AgentModelName, TaskSessionAgent, TaskSessionDefaults,
        TaskSessionEffort, TaskSessionModelEffort, TaskSessionOptions, TaskSessionSnippet,
        TaskSessionSnippetId,
    },
    task_tracker::{
        TrackedTask, TrackedTaskBody, TrackedTaskBoxName, TrackedTaskClaim, TrackedTaskClaimAgent,
        TrackedTaskDraft, TrackedTaskGroup, TrackedTaskListing, TrackedTaskTier, TrackedTaskTitle,
    },
};

use super::{DecodeModelError, agents::encode_harness};
use crate::pb;

impl From<&TrackedTaskListing> for pb::ListTrackedTasksResponse {
    fn from(listing: &TrackedTaskListing) -> Self {
        Self {
            tasks: listing.tasks.iter().map(pb::TrackedTask::from).collect(),
            skipped_task_count: listing.skipped_task_count,
        }
    }
}

impl TryFrom<pb::ListTrackedTasksResponse> for TrackedTaskListing {
    type Error = DecodeModelError;

    fn try_from(response: pb::ListTrackedTasksResponse) -> Result<Self, Self::Error> {
        Ok(Self {
            tasks: response
                .tasks
                .into_iter()
                .map(TrackedTask::try_from)
                .collect::<Result<_, _>>()?,
            skipped_task_count: response.skipped_task_count,
        })
    }
}

impl From<&TrackedTask> for pb::AddTrackedTaskResponse {
    fn from(task: &TrackedTask) -> Self {
        Self {
            task: Some(pb::TrackedTask::from(task)),
        }
    }
}

impl TryFrom<pb::AddTrackedTaskResponse> for TrackedTask {
    type Error = DecodeModelError;

    fn try_from(response: pb::AddTrackedTaskResponse) -> Result<Self, Self::Error> {
        response
            .task
            .ok_or(DecodeModelError::MissingField("task"))?
            .try_into()
    }
}

impl From<&TrackedTaskDraft> for pb::DraftTrackedTaskResponse {
    fn from(draft: &TrackedTaskDraft) -> Self {
        Self {
            title: draft.title.to_string(),
            body: draft.body.as_str().to_owned(),
            body_cut: draft.body.is_cut(),
        }
    }
}

impl TryFrom<pb::DraftTrackedTaskResponse> for TrackedTaskDraft {
    type Error = DecodeModelError;

    fn try_from(response: pb::DraftTrackedTaskResponse) -> Result<Self, Self::Error> {
        Ok(Self {
            title: TrackedTaskTitle::try_new(response.title)
                .map_err(|_| DecodeModelError::InvalidField("title"))?,
            body: TrackedTaskBody::try_new(response.body, response.body_cut)
                .map_err(|_| DecodeModelError::InvalidField("body"))?,
        })
    }
}

impl From<&TrackedTask> for pb::TrackedTask {
    fn from(task: &TrackedTask) -> Self {
        Self {
            id: task.id.to_string(),
            title: task.title.to_string(),
            effort: task.effort.map(encode_tier),
            priority: task.priority.map(encode_tier),
            created_on: task.created_on.to_string(),
            blocked_by: task.blocked_by.iter().map(ToString::to_string).collect(),
            claim: task.claim.as_ref().map(|claim| pb::TrackedTaskClaim {
                agent: claim.agent.to_string(),
                box_name: claim.box_name.as_ref().map(ToString::to_string),
            }),
            body: task.body.as_str().to_owned(),
            body_cut: task.body.is_cut(),
            group: task.group.as_ref().map(ToString::to_string),
        }
    }
}

impl TryFrom<pb::TrackedTask> for TrackedTask {
    type Error = DecodeModelError;

    fn try_from(task: pb::TrackedTask) -> Result<Self, Self::Error> {
        Ok(Self {
            id: task_id(task.id, "id")?,
            title: TrackedTaskTitle::try_new(task.title)
                .map_err(|_| DecodeModelError::InvalidField("title"))?,
            effort: task
                .effort
                .map(|tier| decode_tier(tier, "effort"))
                .transpose()?,
            priority: task
                .priority
                .map(|tier| decode_tier(tier, "priority"))
                .transpose()?,
            created_on: task
                .created_on
                .parse()
                .map_err(|_| DecodeModelError::InvalidField("created_on"))?,
            blocked_by: task
                .blocked_by
                .into_iter()
                .map(|id| task_id(id, "blocked_by"))
                .collect::<Result<_, _>>()?,
            claim: task
                .claim
                .map(|claim| {
                    Ok::<_, DecodeModelError>(TrackedTaskClaim {
                        agent: TrackedTaskClaimAgent::try_new(claim.agent)
                            .map_err(|_| DecodeModelError::InvalidField("claim.agent"))?,
                        box_name: claim
                            .box_name
                            .map(TrackedTaskBoxName::try_new)
                            .transpose()
                            .map_err(|_| DecodeModelError::InvalidField("claim.box_name"))?,
                    })
                })
                .transpose()?,
            group: task
                .group
                .map(TrackedTaskGroup::try_new)
                .transpose()
                .map_err(|_| DecodeModelError::InvalidField("group"))?,
            body: TrackedTaskBody::try_new(task.body, task.body_cut)
                .map_err(|_| DecodeModelError::InvalidField("body"))?,
        })
    }
}

fn task_id(id: String, field: &'static str) -> Result<AgentTaskId, DecodeModelError> {
    AgentTaskId::try_new(id).map_err(|_| DecodeModelError::InvalidField(field))
}

fn encode_tier(tier: TrackedTaskTier) -> i32 {
    match tier {
        TrackedTaskTier::Low => pb::TrackedTaskTier::Low,
        TrackedTaskTier::Medium => pb::TrackedTaskTier::Medium,
        TrackedTaskTier::High => pb::TrackedTaskTier::High,
        TrackedTaskTier::Highest => pb::TrackedTaskTier::Highest,
    }
    .into()
}

fn decode_tier(value: i32, field: &'static str) -> Result<TrackedTaskTier, DecodeModelError> {
    match pb::TrackedTaskTier::try_from(value) {
        Ok(pb::TrackedTaskTier::Low) => Ok(TrackedTaskTier::Low),
        Ok(pb::TrackedTaskTier::Medium) => Ok(TrackedTaskTier::Medium),
        Ok(pb::TrackedTaskTier::High) => Ok(TrackedTaskTier::High),
        Ok(pb::TrackedTaskTier::Highest) => Ok(TrackedTaskTier::Highest),
        Ok(pb::TrackedTaskTier::Unspecified) | Err(_) => Err(DecodeModelError::UnknownEnum(field)),
    }
}

impl From<&TaskSessionOptions> for pb::GetTaskSessionOptionsResponse {
    fn from(options: &TaskSessionOptions) -> Self {
        let defaults = &options.defaults;
        Self {
            snippets: options
                .snippets
                .iter()
                .map(|snippet| pb::TaskSessionSnippet {
                    id: snippet.id.as_str().to_owned(),
                    text: snippet.text.clone(),
                })
                .collect(),
            agents: options
                .agents
                .iter()
                .map(|agent| pb::TaskSessionAgent {
                    harness: encode_harness(agent.harness),
                    accounts: agent.accounts.iter().map(ToString::to_string).collect(),
                })
                .collect(),
            efforts: options.efforts.iter().copied().map(encode_effort).collect(),
            defaults: Some(pb::TaskSessionDefaults {
                agent: encode_harness(defaults.agent.harness),
                account: defaults.agent.account.as_ref().map(ToString::to_string),
                model: defaults
                    .model
                    .as_ref()
                    .map(|model| model.as_str().to_owned()),
                effort: encode_effort(defaults.effort),
                model_efforts: defaults
                    .model_efforts
                    .iter()
                    .map(|entry| pb::TaskSessionModelEffort {
                        model: entry.model.as_str().to_owned(),
                        effort: encode_effort(entry.effort),
                    })
                    .collect(),
                effort_fallback: encode_effort(defaults.effort_fallback),
            }),
        }
    }
}

impl TryFrom<pb::GetTaskSessionOptionsResponse> for TaskSessionOptions {
    type Error = DecodeModelError;

    fn try_from(response: pb::GetTaskSessionOptionsResponse) -> Result<Self, Self::Error> {
        let defaults = response
            .defaults
            .ok_or(DecodeModelError::MissingField("defaults"))?;
        Ok(Self {
            snippets: response
                .snippets
                .into_iter()
                .map(|snippet| {
                    Ok(TaskSessionSnippet {
                        id: TaskSessionSnippetId::try_new(snippet.id)
                            .map_err(|_| DecodeModelError::InvalidField("snippets.id"))?,
                        text: snippet.text,
                    })
                })
                .collect::<Result<_, _>>()?,
            agents: response
                .agents
                .into_iter()
                .map(|agent| {
                    Ok(TaskSessionAgent {
                        harness: decode_harness(agent.harness, "agents.harness")?,
                        accounts: agent
                            .accounts
                            .into_iter()
                            .map(|account| account_name(account, "agents.accounts"))
                            .collect::<Result<_, _>>()?,
                    })
                })
                .collect::<Result<_, _>>()?,
            efforts: response
                .efforts
                .into_iter()
                .map(|effort| decode_effort(effort, "efforts"))
                .collect::<Result<_, _>>()?,
            defaults: TaskSessionDefaults {
                agent: AgentChoice {
                    harness: decode_harness(defaults.agent, "defaults.agent")?,
                    account: defaults
                        .account
                        .map(|account| account_name(account, "defaults.account"))
                        .transpose()?,
                },
                model: defaults
                    .model
                    .map(|model| model_name(model, "defaults.model"))
                    .transpose()?,
                effort: decode_effort(defaults.effort, "defaults.effort")?,
                model_efforts: defaults
                    .model_efforts
                    .into_iter()
                    .map(|entry| {
                        Ok(TaskSessionModelEffort {
                            model: model_name(entry.model, "defaults.model_efforts.model")?,
                            effort: decode_effort(entry.effort, "defaults.model_efforts.effort")?,
                        })
                    })
                    .collect::<Result<_, _>>()?,
                effort_fallback: decode_effort(
                    defaults.effort_fallback,
                    "defaults.effort_fallback",
                )?,
            },
        })
    }
}

/// Refuses a harness this version does not know, since a session cannot run it.
fn decode_harness(value: i32, field: &'static str) -> Result<AgentHarness, DecodeModelError> {
    match pb::AgentHarness::try_from(value) {
        Ok(pb::AgentHarness::ClaudeCode) => Ok(AgentHarness::ClaudeCode),
        Ok(pb::AgentHarness::Codex) => Ok(AgentHarness::Codex),
        Ok(pb::AgentHarness::Unspecified) | Err(_) => Err(DecodeModelError::UnknownEnum(field)),
    }
}

fn account_name(name: String, field: &'static str) -> Result<AgentAccountName, DecodeModelError> {
    AgentAccountName::try_new(name).map_err(|_| DecodeModelError::InvalidField(field))
}

fn model_name(name: String, field: &'static str) -> Result<AgentModelName, DecodeModelError> {
    AgentModelName::try_new(name).map_err(|_| DecodeModelError::InvalidField(field))
}

fn encode_effort(effort: TaskSessionEffort) -> i32 {
    match effort {
        TaskSessionEffort::Low => pb::TaskSessionEffort::Low,
        TaskSessionEffort::Medium => pb::TaskSessionEffort::Medium,
        TaskSessionEffort::High => pb::TaskSessionEffort::High,
        TaskSessionEffort::Xhigh => pb::TaskSessionEffort::Xhigh,
        TaskSessionEffort::Max => pb::TaskSessionEffort::Max,
    }
    .into()
}

fn decode_effort(value: i32, field: &'static str) -> Result<TaskSessionEffort, DecodeModelError> {
    match pb::TaskSessionEffort::try_from(value) {
        Ok(pb::TaskSessionEffort::Low) => Ok(TaskSessionEffort::Low),
        Ok(pb::TaskSessionEffort::Medium) => Ok(TaskSessionEffort::Medium),
        Ok(pb::TaskSessionEffort::High) => Ok(TaskSessionEffort::High),
        Ok(pb::TaskSessionEffort::Xhigh) => Ok(TaskSessionEffort::Xhigh),
        Ok(pb::TaskSessionEffort::Max) => Ok(TaskSessionEffort::Max),
        Ok(pb::TaskSessionEffort::Unspecified) | Err(_) => {
            Err(DecodeModelError::UnknownEnum(field))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn listing() -> TrackedTaskListing {
        let id = |id: &str| AgentTaskId::try_new(id.to_owned()).unwrap();
        TrackedTaskListing {
            tasks: vec![TrackedTask {
                id: id("BET-0010"),
                title: TrackedTaskTitle::try_new("ship".to_owned()).unwrap(),
                effort: Some(TrackedTaskTier::Highest),
                priority: None,
                created_on: jiff::civil::date(2026, 3, 5),
                blocked_by: vec![id("BET-0009")],
                claim: Some(TrackedTaskClaim {
                    agent: TrackedTaskClaimAgent::try_new("claude".to_owned()).unwrap(),
                    box_name: None,
                }),
                group: Some(TrackedTaskGroup::try_new("charts/axes".to_owned()).unwrap()),
                body: TrackedTaskBody::try_new("Plan".to_owned(), true).unwrap(),
            }],
            skipped_task_count: 2,
        }
    }

    fn options() -> TaskSessionOptions {
        let model = |name: &str| AgentModelName::try_new(name.to_owned()).unwrap();
        TaskSessionOptions {
            snippets: vec![TaskSessionSnippet {
                id: TaskSessionSnippetId::worktree(),
                text: None,
            }],
            agents: vec![TaskSessionAgent {
                harness: AgentHarness::Codex,
                accounts: vec![AgentAccountName::try_new("work".to_owned()).unwrap()],
            }],
            efforts: TaskSessionEffort::ALL.to_vec(),
            defaults: TaskSessionDefaults {
                agent: AgentChoice {
                    harness: AgentHarness::ClaudeCode,
                    account: None,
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
    }

    #[test]
    fn listings_round_trip_and_refuse_unknown_tiers() {
        let message = pb::ListTrackedTasksResponse::from(&listing());
        assert_eq!(TrackedTaskListing::try_from(message.clone()), Ok(listing()));

        let mut unknown_tier = message;
        unknown_tier.tasks[0].priority = Some(pb::TrackedTaskTier::Unspecified.into());
        assert_eq!(
            TrackedTaskListing::try_from(unknown_tier),
            Err(DecodeModelError::UnknownEnum("priority"))
        );
    }

    #[test]
    fn added_tasks_and_drafts_round_trip_and_need_their_parts() {
        let task = listing().tasks.remove(0);
        let added = pb::AddTrackedTaskResponse::from(&task);
        assert_eq!(TrackedTask::try_from(added), Ok(task));
        assert_eq!(
            TrackedTask::try_from(pb::AddTrackedTaskResponse { task: None }),
            Err(DecodeModelError::MissingField("task"))
        );

        let draft = TrackedTaskDraft {
            title: TrackedTaskTitle::try_new("fix the chart".to_owned()).unwrap(),
            body: TrackedTaskBody::try_new("- keep axes".to_owned(), true).unwrap(),
        };
        let message = pb::DraftTrackedTaskResponse::from(&draft);
        assert_eq!(TrackedTaskDraft::try_from(message.clone()), Ok(draft));
        assert_eq!(
            TrackedTaskDraft::try_from(pb::DraftTrackedTaskResponse {
                title: " ".to_owned(),
                ..message
            }),
            Err(DecodeModelError::InvalidField("title"))
        );
    }

    #[test]
    fn session_options_round_trip_and_need_their_defaults() {
        let message = pb::GetTaskSessionOptionsResponse::from(&options());
        assert_eq!(TaskSessionOptions::try_from(message.clone()), Ok(options()));

        let without_defaults = pb::GetTaskSessionOptionsResponse {
            defaults: None,
            ..message.clone()
        };
        assert_eq!(
            TaskSessionOptions::try_from(without_defaults),
            Err(DecodeModelError::MissingField("defaults"))
        );
        let mut unknown_agent = message;
        unknown_agent.agents[0].harness = pb::AgentHarness::Unspecified.into();
        assert_eq!(
            TaskSessionOptions::try_from(unknown_agent),
            Err(DecodeModelError::UnknownEnum("agents.harness"))
        );
    }
}
