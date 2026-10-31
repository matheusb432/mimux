use mimux_models::{
    RemoteHost, SessionName,
    agents::{
        AgentActivity, AgentActivityRevision, AgentAnswer, AgentCacheTtl, AgentContextTokens,
        AgentContextUse, AgentConversationId, AgentEvent, AgentFailure, AgentFreeAnswer,
        AgentHarness, AgentPending, AgentPromptCache, AgentQuestion, AgentQuestionAnswer,
        AgentQuestionAnswers, AgentQuestions, AgentReport, AgentStatus, AgentStatusLine,
        AgentStatuses, AgentStep, AgentSubagentId, AgentSubagentIds, AgentTask, AgentTaskId,
        AgentTaskIds, AgentTaskSummary, AgentText, AgentTime, AgentToolName, AgentToolUseId,
        AgentTurnEnding, AgentsSnapshot, ClaudeHome, RemoteHostAgents, RemoteHostAgentsObservation,
    },
    terminal_activity::TerminalPaneId,
};

use super::DecodeModelError;
use crate::pb;

/// A report and the tmux server its pane belongs to.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AgentReportRequest {
    pub tmux_socket_path: String,
    pub report: AgentReport,
}

/// An answer to an agent on this machine, or on a configured host.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AgentAnswerRequest {
    pub host: Option<RemoteHost>,
    pub conversation: AgentConversationId,
    pub revision: AgentActivityRevision,
    pub answer: AgentAnswer,
}

fn text(value: String, field: &'static str) -> Result<AgentText, DecodeModelError> {
    AgentText::try_new(value).map_err(|_| DecodeModelError::InvalidField(field))
}

fn optional_text(
    value: Option<String>,
    field: &'static str,
) -> Result<Option<AgentText>, DecodeModelError> {
    value.map(|value| text(value, field)).transpose()
}

fn tool_use(value: Option<String>) -> Result<Option<AgentToolUseId>, DecodeModelError> {
    value
        .map(AgentToolUseId::try_new)
        .transpose()
        .map_err(|_| DecodeModelError::InvalidField("tool_use_id"))
}

fn conversation(value: String) -> Result<AgentConversationId, DecodeModelError> {
    AgentConversationId::try_new(value)
        .map_err(|_| DecodeModelError::InvalidField("conversation_id"))
}

fn context(percent: u32) -> Result<AgentContextUse, DecodeModelError> {
    u8::try_from(percent)
        .ok()
        .and_then(|percent| AgentContextUse::try_new(percent).ok())
        .ok_or(DecodeModelError::InvalidField("context_used_percent"))
}

fn subagent(value: String, field: &'static str) -> Result<AgentSubagentId, DecodeModelError> {
    AgentSubagentId::try_new(value).map_err(|_| DecodeModelError::InvalidField(field))
}

/// A harness this version does not know, and earlier versions' unspecified one, read as Claude
/// Code.
pub(super) fn decode_harness(value: i32) -> AgentHarness {
    match pb::AgentHarness::try_from(value) {
        Ok(pb::AgentHarness::Codex) => AgentHarness::Codex,
        _ => AgentHarness::ClaudeCode,
    }
}

pub(super) fn encode_harness(harness: AgentHarness) -> i32 {
    match harness {
        AgentHarness::ClaudeCode => pb::AgentHarness::ClaudeCode,
        AgentHarness::Codex => pb::AgentHarness::Codex,
    }
    .into()
}

fn claude_home(
    value: Option<String>,
    field: &'static str,
) -> Result<Option<ClaudeHome>, DecodeModelError> {
    value
        .map(ClaudeHome::try_new)
        .transpose()
        .map_err(|_| DecodeModelError::InvalidField(field))
}

impl From<AgentPromptCache> for pb::AgentPromptCache {
    fn from(cache: AgentPromptCache) -> Self {
        let ttl = match cache.ttl {
            AgentCacheTtl::FiveMinutes => pb::AgentCacheTtl::FiveMinutes,
            AgentCacheTtl::OneHour => pb::AgentCacheTtl::OneHour,
        };
        Self {
            ttl: ttl.into(),
            expires_at_unix_micros: cache.expires_at.unix_micros(),
        }
    }
}

fn decode_prompt_cache(
    cache: Option<pb::AgentPromptCache>,
    field: &'static str,
) -> Result<Option<AgentPromptCache>, DecodeModelError> {
    cache
        .map(|cache| {
            let ttl = match pb::AgentCacheTtl::try_from(cache.ttl) {
                Ok(pb::AgentCacheTtl::FiveMinutes) => AgentCacheTtl::FiveMinutes,
                Ok(pb::AgentCacheTtl::OneHour) => AgentCacheTtl::OneHour,
                Ok(pb::AgentCacheTtl::Unspecified) | Err(_) => {
                    return Err(DecodeModelError::InvalidField(field));
                }
            };
            Ok(AgentPromptCache {
                ttl,
                expires_at: AgentTime::from_unix_micros(cache.expires_at_unix_micros),
            })
        })
        .transpose()
}

impl From<&AgentStatusLine> for pb::AgentStatusLine {
    fn from(status_line: &AgentStatusLine) -> Self {
        Self {
            context_used_percent: status_line.context.map(|context| context.percent().into()),
            context_tokens: status_line.context_tokens.map(AgentContextTokens::get),
            prompt_cache: status_line.prompt_cache.map(Into::into),
            session_name: status_line.session_name.as_ref().map(ToString::to_string),
        }
    }
}

fn decode_status_line(
    status_line: pb::AgentStatusLine,
) -> Result<AgentStatusLine, DecodeModelError> {
    Ok(AgentStatusLine {
        context: status_line.context_used_percent.map(context).transpose()?,
        context_tokens: status_line.context_tokens.map(AgentContextTokens::new),
        prompt_cache: decode_prompt_cache(status_line.prompt_cache, "status_line.prompt_cache")?,
        session_name: optional_text(status_line.session_name, "status_line.session_name")?,
    })
}

impl From<&AgentStep> for pb::AgentStep {
    fn from(step: &AgentStep) -> Self {
        Self {
            tool: step.tool.to_string(),
            summary: step.summary.as_ref().map(ToString::to_string),
        }
    }
}

fn decode_step(step: Option<pb::AgentStep>) -> Result<AgentStep, DecodeModelError> {
    let step = step.ok_or(DecodeModelError::MissingField("step"))?;
    Ok(AgentStep {
        tool: AgentToolName::try_new(step.tool)
            .map_err(|_| DecodeModelError::InvalidField("step.tool"))?,
        summary: optional_text(step.summary, "step.summary")?,
    })
}

impl From<&AgentQuestions> for pb::AgentQuestions {
    fn from(questions: &AgentQuestions) -> Self {
        Self {
            questions: questions
                .as_slice()
                .iter()
                .map(|question| pb::AgentQuestion {
                    header: question.header().map(ToString::to_string),
                    text: question.text().to_string(),
                    multi_select: question.multi_select(),
                    options: question.options().iter().map(ToString::to_string).collect(),
                    option_descriptions: question
                        .descriptions()
                        .iter()
                        .map(|description| {
                            description
                                .as_ref()
                                .map(ToString::to_string)
                                .unwrap_or_default()
                        })
                        .collect(),
                })
                .collect(),
        }
    }
}

fn decode_questions(
    questions: Option<pb::AgentQuestions>,
) -> Result<AgentQuestions, DecodeModelError> {
    let questions = questions
        .ok_or(DecodeModelError::MissingField("questions"))?
        .questions
        .into_iter()
        .map(|question| {
            let asked = AgentQuestion::try_new(
                optional_text(question.header, "questions.header")?,
                text(question.text, "questions.text")?,
                question.multi_select,
                question
                    .options
                    .into_iter()
                    .map(|option| text(option, "questions.options"))
                    .collect::<Result<_, _>>()?,
            )
            .map_err(|_| DecodeModelError::InvalidField("questions.options"))?;
            // Earlier versions describe no option.
            if question.option_descriptions.is_empty() {
                return Ok(asked);
            }
            let descriptions = question
                .option_descriptions
                .into_iter()
                .map(|description| {
                    (!description.is_empty())
                        .then(|| text(description, "questions.option_descriptions"))
                        .transpose()
                })
                .collect::<Result<_, _>>()?;
            asked
                .with_descriptions(descriptions)
                .map_err(|_| DecodeModelError::InvalidField("questions.option_descriptions"))
        })
        .collect::<Result<_, _>>()?;
    AgentQuestions::try_new(questions).map_err(|_| DecodeModelError::InvalidField("questions"))
}

impl From<&AgentFailure> for pb::AgentFailure {
    fn from(failure: &AgentFailure) -> Self {
        Self {
            kind: failure.kind.to_string(),
            message: failure.message.as_ref().map(ToString::to_string),
        }
    }
}

fn decode_failure(failure: pb::AgentFailure) -> Result<AgentFailure, DecodeModelError> {
    Ok(AgentFailure {
        kind: text(failure.kind, "failure.kind")?,
        message: optional_text(failure.message, "failure.message")?,
    })
}

impl From<&AgentReportRequest> for pb::ReportAgentEventRequest {
    fn from(request: &AgentReportRequest) -> Self {
        use pb::report_agent_event_request::Event;

        let report = &request.report;
        let event = match &report.event {
            AgentEvent::SessionStarted => Event::SessionStarted(pb::AgentSessionStarted {}),
            AgentEvent::PromptSubmitted => Event::PromptSubmitted(pb::AgentPromptSubmitted {}),
            AgentEvent::ToolStarted {
                step,
                tool_use,
                by_subagent,
            } => Event::ToolStarted(pb::AgentToolStarted {
                step: Some(step.into()),
                tool_use_id: tool_use.as_ref().map(|id| id.as_ref().to_owned()),
                by_subagent: *by_subagent,
            }),
            AgentEvent::PermissionRequested(step) => Event::PermissionRequested(step.into()),
            AgentEvent::QuestionsAsked {
                questions,
                tool_use,
            } => Event::QuestionsAsked(pb::AgentQuestionsAsked {
                questions: Some(questions.into()),
                tool_use_id: tool_use.as_ref().map(|id| id.as_ref().to_owned()),
            }),
            AgentEvent::ToolFinished {
                tool_use,
                interrupted,
                by_subagent,
            } => Event::ToolFinished(pb::AgentToolFinished {
                tool_use_id: tool_use.as_ref().map(|id| id.as_ref().to_owned()),
                interrupted: *interrupted,
                by_subagent: *by_subagent,
            }),
            AgentEvent::AnswerStarted => Event::AnswerStarted(pb::AgentAnswerStarted {}),
            AgentEvent::AnswerFinished => Event::AnswerFinished(pb::AgentAnswerFinished {}),
            AgentEvent::SubagentStarted(id) => Event::SubagentStarted(id.as_ref().to_owned()),
            AgentEvent::SubagentStopped(id) => Event::SubagentStopped(id.as_ref().to_owned()),
            AgentEvent::Idle => Event::Idle(pb::AgentIdle {}),
            AgentEvent::InputRequested(message) => Event::InputRequested(message.to_string()),
            AgentEvent::TurnStopped {
                background_subagents,
            } => Event::TurnStopped(pb::AgentTurnStopped {
                background_subagent_ids: background_subagents
                    .iter()
                    .flat_map(AgentSubagentIds::as_slice)
                    .map(|id| id.as_ref().to_owned())
                    .collect(),
                background_listed: background_subagents.is_some(),
            }),
            AgentEvent::TurnFailed(failure) => Event::TurnFailed(failure.into()),
            AgentEvent::SessionEnded => Event::SessionEnded(pb::AgentSessionEnded {}),
            AgentEvent::StatusMeasured(status_line) => Event::StatusLine(status_line.into()),
        };
        Self {
            conversation_id: report.conversation.to_string(),
            tmux_socket_path: request.tmux_socket_path.clone(),
            pane_id: report.pane.get(),
            observed_at_unix_micros: report.observed_at.unix_micros(),
            task_ids: report
                .tasks
                .as_slice()
                .iter()
                .map(ToString::to_string)
                .collect(),
            claude_home: report.claude_home.as_ref().map(ToString::to_string),
            harness: encode_harness(report.harness),
            event: Some(event),
        }
    }
}

impl TryFrom<pb::ReportAgentEventRequest> for AgentReportRequest {
    type Error = DecodeModelError;

    fn try_from(request: pb::ReportAgentEventRequest) -> Result<Self, Self::Error> {
        use pb::report_agent_event_request::Event;

        let event = match request
            .event
            .ok_or(DecodeModelError::MissingField("event"))?
        {
            Event::SessionStarted(_) => AgentEvent::SessionStarted,
            Event::PromptSubmitted(_) => AgentEvent::PromptSubmitted,
            Event::ToolStarted(started) => AgentEvent::ToolStarted {
                step: decode_step(started.step)?,
                tool_use: tool_use(started.tool_use_id)?,
                by_subagent: started.by_subagent,
            },
            Event::PermissionRequested(step) => {
                AgentEvent::PermissionRequested(decode_step(Some(step))?)
            }
            Event::QuestionsAsked(asked) => AgentEvent::QuestionsAsked {
                questions: decode_questions(asked.questions)?,
                tool_use: tool_use(asked.tool_use_id)?,
            },
            Event::ToolFinished(finished) => AgentEvent::ToolFinished {
                tool_use: tool_use(finished.tool_use_id)?,
                interrupted: finished.interrupted,
                by_subagent: finished.by_subagent,
            },
            Event::AnswerStarted(_) => AgentEvent::AnswerStarted,
            Event::AnswerFinished(_) => AgentEvent::AnswerFinished,
            Event::SubagentStarted(id) => {
                AgentEvent::SubagentStarted(subagent(id, "subagent_started")?)
            }
            Event::SubagentStopped(id) => {
                AgentEvent::SubagentStopped(subagent(id, "subagent_stopped")?)
            }
            Event::Idle(_) => AgentEvent::Idle,
            Event::InputRequested(message) => {
                AgentEvent::InputRequested(text(message, "input_requested")?)
            }
            Event::TurnStopped(stopped) => AgentEvent::TurnStopped {
                background_subagents: stopped
                    .background_listed
                    .then(|| {
                        stopped
                            .background_subagent_ids
                            .into_iter()
                            .map(|id| subagent(id, "turn_stopped.background_subagent_ids"))
                            .collect::<Result<Vec<_>, _>>()
                            .map(AgentSubagentIds::from_ids)
                    })
                    .transpose()?,
            },
            Event::TurnFailed(failure) => AgentEvent::TurnFailed(decode_failure(failure)?),
            Event::SessionEnded(_) => AgentEvent::SessionEnded,
            Event::ContextUsedPercent(percent) => AgentEvent::StatusMeasured(AgentStatusLine {
                context: Some(context(percent)?),
                ..AgentStatusLine::default()
            }),
            Event::StatusLine(status_line) => {
                AgentEvent::StatusMeasured(decode_status_line(status_line)?)
            }
        };
        let tasks = request
            .task_ids
            .into_iter()
            .map(AgentTaskId::try_new)
            .collect::<Result<_, _>>()
            .ok()
            .and_then(|ids| AgentTaskIds::try_new(ids).ok())
            .ok_or(DecodeModelError::InvalidField("task_ids"))?;
        Ok(Self {
            tmux_socket_path: request.tmux_socket_path,
            report: AgentReport {
                conversation: conversation(request.conversation_id)?,
                pane: TerminalPaneId::new(request.pane_id),
                observed_at: AgentTime::from_unix_micros(request.observed_at_unix_micros),
                tasks,
                harness: decode_harness(request.harness),
                claude_home: claude_home(request.claude_home, "claude_home")?,
                event,
            },
        })
    }
}

impl From<&AgentStatus> for pb::Agent {
    fn from(agent: &AgentStatus) -> Self {
        use pb::{agent::Activity, agent_pending::Request};

        let activity = match &agent.activity {
            AgentActivity::Working => Activity::Working(pb::AgentWorking {}),
            AgentActivity::Waiting(pending) => Activity::Waiting(pb::AgentPending {
                request: Some(match pending {
                    AgentPending::Permission(step) => Request::Permission(step.into()),
                    AgentPending::Questions(questions) => Request::Questions(questions.into()),
                    AgentPending::Input(message) => Request::Input(message.to_string()),
                }),
            }),
            AgentActivity::Done(ending) => Activity::Done(pb::AgentDone {
                ending: match ending {
                    None => pb::AgentTurnEnding::Unspecified,
                    Some(AgentTurnEnding::Answered) => pb::AgentTurnEnding::Answered,
                    Some(AgentTurnEnding::Aborted) => pb::AgentTurnEnding::Aborted,
                }
                .into(),
            }),
            AgentActivity::Errored(failure) => Activity::Errored(failure.into()),
        };
        Self {
            conversation_id: agent.conversation.to_string(),
            session_name: agent.session.to_string(),
            pane_id: agent.pane.get(),
            activity_revision: agent.activity_revision.get(),
            activity: Some(activity),
            step: agent.step.as_ref().map(Into::into),
            turn_started_at_unix_micros: agent.turn_started_at.map(AgentTime::unix_micros),
            activity_changed_at_unix_micros: agent.activity_changed_at.unix_micros(),
            context_used_percent: agent.context.map(|context| context.percent().into()),
            tasks: agent
                .tasks
                .iter()
                .map(|task| pb::AgentTask {
                    id: task.id.to_string(),
                    title: task
                        .summary
                        .as_ref()
                        .map(|summary| summary.title.to_string()),
                    status: task
                        .summary
                        .as_ref()
                        .map(|summary| summary.status.to_string()),
                })
                .collect(),
            running_tool: agent.running_tool.as_ref().map(ToString::to_string),
            answering: agent.answering,
            live_subagents: agent.live_subagents,
            prompt_cache: agent.prompt_cache.map(Into::into),
            context_tokens: agent.context_tokens.map(AgentContextTokens::get),
            title: agent.title.as_ref().map(ToString::to_string),
            claude_home: agent.claude_home.as_ref().map(ToString::to_string),
            harness: encode_harness(agent.harness),
        }
    }
}

impl TryFrom<pb::Agent> for AgentStatus {
    type Error = DecodeModelError;

    fn try_from(agent: pb::Agent) -> Result<Self, Self::Error> {
        use pb::{agent::Activity, agent_pending::Request};

        let activity = match agent
            .activity
            .ok_or(DecodeModelError::MissingField("agent.activity"))?
        {
            Activity::Working(_) => AgentActivity::Working,
            Activity::Waiting(pending) => AgentActivity::Waiting(
                match pending
                    .request
                    .ok_or(DecodeModelError::MissingField("agent.waiting"))?
                {
                    Request::Permission(step) => AgentPending::Permission(decode_step(Some(step))?),
                    Request::Questions(questions) => {
                        AgentPending::Questions(decode_questions(Some(questions))?)
                    }
                    Request::Input(message) => AgentPending::Input(text(message, "agent.input")?),
                },
            ),
            // An ending a later version names reads as none.
            Activity::Done(done) => {
                AgentActivity::Done(match pb::AgentTurnEnding::try_from(done.ending) {
                    Ok(pb::AgentTurnEnding::Answered) => Some(AgentTurnEnding::Answered),
                    Ok(pb::AgentTurnEnding::Aborted) => Some(AgentTurnEnding::Aborted),
                    Ok(pb::AgentTurnEnding::Unspecified) | Err(_) => None,
                })
            }
            Activity::Errored(failure) => AgentActivity::Errored(decode_failure(failure)?),
        };
        let tasks = agent
            .tasks
            .into_iter()
            .map(|task| {
                let summary = match (task.title, task.status) {
                    (Some(title), Some(status)) => Some(AgentTaskSummary {
                        title: text(title, "agent.tasks.title")?,
                        status: text(status, "agent.tasks.status")?,
                    }),
                    (None, None) => None,
                    _ => return Err(DecodeModelError::InvalidField("agent.tasks")),
                };
                Ok(AgentTask {
                    id: AgentTaskId::try_new(task.id)
                        .map_err(|_| DecodeModelError::InvalidField("agent.tasks.id"))?,
                    summary,
                })
            })
            .collect::<Result<_, _>>()?;
        Ok(Self {
            conversation: conversation(agent.conversation_id)?,
            session: SessionName::try_new(agent.session_name)
                .map_err(|_| DecodeModelError::InvalidField("agent.session_name"))?,
            pane: TerminalPaneId::new(agent.pane_id),
            activity,
            activity_revision: AgentActivityRevision::new(agent.activity_revision),
            step: agent.step.map(|step| decode_step(Some(step))).transpose()?,
            turn_started_at: agent
                .turn_started_at_unix_micros
                .map(AgentTime::from_unix_micros),
            activity_changed_at: AgentTime::from_unix_micros(agent.activity_changed_at_unix_micros),
            context: agent.context_used_percent.map(context).transpose()?,
            tasks,
            running_tool: agent
                .running_tool
                .map(|tool| {
                    AgentToolName::try_new(tool)
                        .map_err(|_| DecodeModelError::InvalidField("agent.running_tool"))
                })
                .transpose()?,
            answering: agent.answering,
            live_subagents: agent.live_subagents,
            prompt_cache: decode_prompt_cache(agent.prompt_cache, "agent.prompt_cache")?,
            context_tokens: agent.context_tokens.map(AgentContextTokens::new),
            title: optional_text(agent.title, "agent.title")?,
            harness: decode_harness(agent.harness),
            claude_home: claude_home(agent.claude_home, "agent.claude_home")?,
        })
    }
}

fn decode_statuses(agents: Vec<pb::Agent>) -> Result<AgentStatuses, DecodeModelError> {
    let agents = agents
        .into_iter()
        .map(AgentStatus::try_from)
        .collect::<Result<_, _>>()?;
    AgentStatuses::try_new(agents).map_err(|_| DecodeModelError::InvalidField("agents"))
}

impl From<&AgentsSnapshot> for pb::WatchAgentsResponse {
    fn from(snapshot: &AgentsSnapshot) -> Self {
        use pb::remote_host_agents::Observation;

        Self {
            agents: snapshot.local.as_slice().iter().map(Into::into).collect(),
            remote_hosts: snapshot
                .remote_hosts
                .iter()
                .map(|remote| pb::RemoteHostAgents {
                    host: remote.host.to_string(),
                    observation: match &remote.observation {
                        RemoteHostAgentsObservation::Pending => None,
                        RemoteHostAgentsObservation::Observed(agents) => {
                            Some(Observation::Observed(pb::AgentList {
                                agents: agents.as_slice().iter().map(Into::into).collect(),
                            }))
                        }
                        RemoteHostAgentsObservation::Unreachable(reason) => {
                            Some(Observation::Unreachable(reason.clone()))
                        }
                    },
                })
                .collect(),
        }
    }
}

impl TryFrom<pb::WatchAgentsResponse> for AgentsSnapshot {
    type Error = DecodeModelError;

    fn try_from(response: pb::WatchAgentsResponse) -> Result<Self, Self::Error> {
        use pb::remote_host_agents::Observation;

        Ok(Self {
            local: decode_statuses(response.agents)?,
            remote_hosts: response
                .remote_hosts
                .into_iter()
                .map(|remote| {
                    Ok(RemoteHostAgents {
                        host: RemoteHost::try_new(remote.host)
                            .map_err(|_| DecodeModelError::InvalidField("remote_hosts.host"))?,
                        observation: match remote.observation {
                            None => RemoteHostAgentsObservation::Pending,
                            Some(Observation::Observed(list)) => {
                                RemoteHostAgentsObservation::Observed(decode_statuses(list.agents)?)
                            }
                            Some(Observation::Unreachable(reason)) => {
                                RemoteHostAgentsObservation::Unreachable(reason)
                            }
                        },
                    })
                })
                .collect::<Result<_, DecodeModelError>>()?,
        })
    }
}

impl From<&AgentQuestionAnswers> for pb::AgentQuestionAnswers {
    fn from(answers: &AgentQuestionAnswers) -> Self {
        Self {
            answers: answers
                .as_slice()
                .iter()
                .map(|answer| pb::AgentQuestionAnswer {
                    option_indexes: answer.options().iter().copied().map(Into::into).collect(),
                    free_answer: answer.free().map(|free| free.as_ref().to_owned()),
                })
                .collect(),
        }
    }
}

impl TryFrom<pb::AgentQuestionAnswers> for AgentQuestionAnswers {
    type Error = DecodeModelError;

    fn try_from(answers: pb::AgentQuestionAnswers) -> Result<Self, Self::Error> {
        let answers = answers
            .answers
            .into_iter()
            .map(|answer| {
                let options = answer
                    .option_indexes
                    .into_iter()
                    .map(u8::try_from)
                    .collect::<Result<_, _>>()
                    .map_err(|_| DecodeModelError::InvalidField("questions.option_indexes"))?;
                let free = answer
                    .free_answer
                    .map(AgentFreeAnswer::try_new)
                    .transpose()
                    .map_err(|_| DecodeModelError::InvalidField("questions.free_answer"))?;
                AgentQuestionAnswer::try_new(options, free)
                    .map_err(|_| DecodeModelError::InvalidField("questions.answers"))
            })
            .collect::<Result<_, _>>()?;
        Self::try_new(answers).map_err(|_| DecodeModelError::InvalidField("questions"))
    }
}

impl From<&AgentAnswerRequest> for pb::AnswerAgentRequest {
    fn from(request: &AgentAnswerRequest) -> Self {
        use pb::answer_agent_request::Answer;

        let answer = match &request.answer {
            AgentAnswer::AllowOnce => {
                Answer::Permission(pb::AgentPermissionAnswer::AllowOnce.into())
            }
            AgentAnswer::Deny => Answer::Permission(pb::AgentPermissionAnswer::Deny.into()),
            AgentAnswer::Option(index) => Answer::OptionIndex((*index).into()),
            AgentAnswer::Questions(answers) => Answer::Questions(answers.into()),
            AgentAnswer::Retry => Answer::Retry(pb::AgentRetry {}),
        };
        Self {
            host: request.host.as_ref().map(ToString::to_string),
            conversation_id: request.conversation.to_string(),
            activity_revision: request.revision.get(),
            answer: Some(answer),
        }
    }
}

impl TryFrom<pb::AnswerAgentRequest> for AgentAnswerRequest {
    type Error = DecodeModelError;

    fn try_from(request: pb::AnswerAgentRequest) -> Result<Self, Self::Error> {
        use pb::answer_agent_request::Answer;

        let answer = match request
            .answer
            .ok_or(DecodeModelError::MissingField("answer"))?
        {
            Answer::Permission(answer) => match pb::AgentPermissionAnswer::try_from(answer) {
                Ok(pb::AgentPermissionAnswer::AllowOnce) => AgentAnswer::AllowOnce,
                Ok(pb::AgentPermissionAnswer::Deny) => AgentAnswer::Deny,
                Ok(pb::AgentPermissionAnswer::Unspecified) | Err(_) => {
                    return Err(DecodeModelError::UnknownEnum("permission"));
                }
            },
            Answer::OptionIndex(index) => AgentAnswer::Option(
                u8::try_from(index).map_err(|_| DecodeModelError::InvalidField("option_index"))?,
            ),
            Answer::Questions(answers) => AgentAnswer::Questions(answers.try_into()?),
            Answer::Retry(_) => AgentAnswer::Retry,
        };
        Ok(Self {
            host: request
                .host
                .map(RemoteHost::try_new)
                .transpose()
                .map_err(|_| DecodeModelError::InvalidField("host"))?,
            conversation: conversation(request.conversation_id)?,
            revision: AgentActivityRevision::new(request.activity_revision),
            answer,
        })
    }
}

#[cfg(test)]
mod tests {
    use mimux_models::{
        agents::{AgentPaneObservation, AgentRegistry},
        terminal_activity::TerminalForeground,
    };

    use super::*;

    fn agent_text(raw: &str) -> AgentText {
        AgentText::from_text(raw).unwrap()
    }

    fn report(at: i64, event: AgentEvent) -> AgentReport {
        AgentReport {
            conversation: AgentConversationId::try_new("conversation".to_owned()).unwrap(),
            pane: TerminalPaneId::new(4),
            observed_at: AgentTime::from_unix_micros(at),
            tasks: AgentTaskIds::try_new(vec![AgentTaskId::try_new("MUX-1".to_owned()).unwrap()])
                .unwrap(),
            harness: AgentHarness::ClaudeCode,
            claude_home: ClaudeHome::try_new("/home/ana/.claude-work".to_owned()).ok(),
            event,
        }
    }

    fn questions() -> AgentQuestions {
        AgentQuestions::try_new(vec![
            AgentQuestion::try_new(
                Some(agent_text("Color")),
                agent_text("Which color?"),
                false,
                vec![agent_text("Red"), agent_text("Blue")],
            )
            .and_then(|question| question.with_descriptions(vec![Some(agent_text("Warm")), None]))
            .unwrap(),
        ])
        .unwrap()
    }

    #[test]
    fn every_report_round_trips() {
        let step = AgentStep {
            tool: AgentToolName::from_text("Bash").unwrap(),
            summary: AgentText::from_text("just test"),
        };
        let tool_use = AgentToolUseId::try_new("toolu_1".to_owned()).ok();
        let subagent = AgentSubagentId::try_new("a1".to_owned()).unwrap();
        let events = [
            AgentEvent::SessionStarted,
            AgentEvent::PromptSubmitted,
            AgentEvent::ToolStarted {
                step: step.clone(),
                tool_use: tool_use.clone(),
                by_subagent: true,
            },
            AgentEvent::PermissionRequested(step),
            AgentEvent::QuestionsAsked {
                questions: questions(),
                tool_use: None,
            },
            AgentEvent::ToolFinished {
                tool_use,
                interrupted: true,
                by_subagent: false,
            },
            AgentEvent::AnswerStarted,
            AgentEvent::AnswerFinished,
            AgentEvent::SubagentStarted(subagent.clone()),
            AgentEvent::SubagentStopped(subagent.clone()),
            AgentEvent::Idle,
            AgentEvent::InputRequested(agent_text("Claude needs your permission")),
            AgentEvent::TurnStopped {
                background_subagents: None,
            },
            AgentEvent::TurnStopped {
                background_subagents: Some(AgentSubagentIds::from_ids([subagent])),
            },
            AgentEvent::TurnStopped {
                background_subagents: Some(AgentSubagentIds::default()),
            },
            AgentEvent::TurnFailed(AgentFailure {
                kind: agent_text("overloaded"),
                message: None,
            }),
            AgentEvent::SessionEnded,
            AgentEvent::StatusMeasured(AgentStatusLine {
                context: AgentContextUse::try_new(42).ok(),
                context_tokens: Some(AgentContextTokens::new(150_000)),
                prompt_cache: Some(AgentPromptCache {
                    ttl: AgentCacheTtl::FiveMinutes,
                    expires_at: AgentTime::from_unix_micros(1_792_345_678_000_000),
                }),
                session_name: AgentText::from_text("orchard"),
            }),
            AgentEvent::StatusMeasured(AgentStatusLine::default()),
        ];
        for event in events {
            let request = AgentReportRequest {
                tmux_socket_path: "/tmp/tmux-1000/default".to_owned(),
                report: report(7, event),
            };
            let encoded = pb::ReportAgentEventRequest::from(&request);
            assert_eq!(AgentReportRequest::try_from(encoded), Ok(request));
        }
    }

    #[test]
    fn reports_reject_invalid_fields() {
        let request = AgentReportRequest {
            tmux_socket_path: String::new(),
            report: report(1, AgentEvent::SessionStarted),
        };
        let mut encoded = pb::ReportAgentEventRequest::from(&request);
        encoded.event = Some(pb::report_agent_event_request::Event::ContextUsedPercent(
            101,
        ));
        assert_eq!(
            AgentReportRequest::try_from(encoded.clone()),
            Err(DecodeModelError::InvalidField("context_used_percent"))
        );
        encoded.event = None;
        assert_eq!(
            AgentReportRequest::try_from(encoded.clone()),
            Err(DecodeModelError::MissingField("event"))
        );
        encoded.event = Some(pb::report_agent_event_request::Event::Idle(
            pb::AgentIdle {},
        ));
        encoded.task_ids = vec!["MUX-1".to_owned(), "MUX-1".to_owned()];
        assert_eq!(
            AgentReportRequest::try_from(encoded),
            Err(DecodeModelError::InvalidField("task_ids"))
        );
    }

    #[test]
    fn snapshots_round_trip_with_every_activity_and_host_observation() {
        let mut registry = AgentRegistry::default();
        registry.apply(report(1, AgentEvent::PromptSubmitted));
        registry.apply(report(
            2,
            AgentEvent::QuestionsAsked {
                questions: questions(),
                tool_use: None,
            },
        ));
        registry.observe_panes(&[AgentPaneObservation {
            pane: TerminalPaneId::new(4),
            session: SessionName::try_new("mimux".to_owned()).unwrap(),
            foreground: TerminalForeground::from_process_name("claude"),
        }]);
        registry.set_task_summary(
            AgentTaskId::try_new("MUX-1".to_owned()).unwrap(),
            Some(AgentTaskSummary {
                title: agent_text("A task"),
                status: agent_text("active"),
            }),
        );
        let host = |raw: &str| RemoteHost::try_new(raw.to_owned()).unwrap();
        let snapshot = AgentsSnapshot {
            local: registry.statuses(),
            remote_hosts: vec![
                RemoteHostAgents {
                    host: host("gus"),
                    observation: RemoteHostAgentsObservation::Observed(registry.statuses()),
                },
                RemoteHostAgents {
                    host: host("pending"),
                    observation: RemoteHostAgentsObservation::Pending,
                },
                RemoteHostAgents {
                    host: host("gone"),
                    observation: RemoteHostAgentsObservation::Unreachable("timeout".to_owned()),
                },
            ],
        };
        assert_eq!(snapshot.local.as_slice().len(), 1);
        let encoded = pb::WatchAgentsResponse::from(&snapshot);
        assert_eq!(AgentsSnapshot::try_from(encoded), Ok(snapshot));
    }

    #[test]
    fn agents_round_trip_their_signals_and_read_a_previous_versions_without_them() {
        let mut registry = AgentRegistry::default();
        registry.apply(report(1, AgentEvent::PromptSubmitted));
        registry.observe_panes(&[AgentPaneObservation {
            pane: TerminalPaneId::new(4),
            session: SessionName::try_new("mimux".to_owned()).unwrap(),
            foreground: TerminalForeground::from_process_name("claude"),
        }]);
        let mut agent = registry.statuses().into_vec().remove(0);
        agent.activity = AgentActivity::Done(Some(AgentTurnEnding::Aborted));
        agent.running_tool = AgentToolName::from_text("Agent");
        agent.answering = true;
        agent.live_subagents = 2;
        agent.prompt_cache = Some(AgentPromptCache {
            ttl: AgentCacheTtl::OneHour,
            expires_at: AgentTime::from_unix_micros(5),
        });
        agent.context_tokens = Some(AgentContextTokens::new(150_000));
        agent.title = AgentText::from_text("orchard");
        agent.harness = AgentHarness::Codex;
        let encoded = pb::Agent::from(&agent);
        assert_eq!(AgentStatus::try_from(encoded.clone()), Ok(agent.clone()));

        let previous = pb::Agent {
            running_tool: None,
            answering: false,
            live_subagents: 0,
            prompt_cache: None,
            context_tokens: None,
            title: None,
            claude_home: None,
            harness: pb::AgentHarness::Unspecified.into(),
            activity: Some(pb::agent::Activity::Done(pb::AgentDone { ending: 7 })),
            ..encoded
        };
        let read = AgentStatus::try_from(previous).unwrap();
        assert_eq!(read.activity, AgentActivity::Done(None));
        assert_eq!((read.running_tool, read.claude_home), (None, None));
        assert_eq!(read.harness, AgentHarness::ClaudeCode);
    }

    #[test]
    fn questions_from_a_previous_version_describe_no_option() {
        let mut encoded = pb::AgentQuestions::from(&questions());
        assert_eq!(encoded.questions[0].option_descriptions, ["Warm", ""]);
        encoded.questions[0].option_descriptions.clear();
        let decoded = decode_questions(Some(encoded.clone())).unwrap();
        assert_eq!(decoded.as_slice()[0].descriptions(), [None, None]);
        encoded.questions[0].option_descriptions = vec!["Warm".to_owned()];
        assert_eq!(
            decode_questions(Some(encoded)),
            Err(DecodeModelError::InvalidField(
                "questions.option_descriptions"
            ))
        );
    }

    #[test]
    fn answers_round_trip_and_reject_unknown_permissions() {
        let whole_call = AgentQuestionAnswers::try_new(vec![
            AgentQuestionAnswer::try_new(vec![1], None).unwrap(),
            AgentQuestionAnswer::try_new(
                vec![0, 2],
                AgentFreeAnswer::try_new("Peas".to_owned()).ok(),
            )
            .unwrap(),
        ])
        .unwrap();
        for answer in [
            AgentAnswer::AllowOnce,
            AgentAnswer::Deny,
            AgentAnswer::Option(3),
            AgentAnswer::Questions(whole_call),
            AgentAnswer::Retry,
        ] {
            let request = AgentAnswerRequest {
                host: RemoteHost::try_new("gus".to_owned()).ok(),
                conversation: AgentConversationId::try_new("c".to_owned()).unwrap(),
                revision: AgentActivityRevision::new(9),
                answer,
            };
            let encoded = pb::AnswerAgentRequest::from(&request);
            assert_eq!(AgentAnswerRequest::try_from(encoded), Ok(request));
        }
        let unknown = pb::AnswerAgentRequest {
            host: None,
            conversation_id: "c".to_owned(),
            activity_revision: 0,
            answer: Some(pb::answer_agent_request::Answer::Permission(0)),
        };
        assert_eq!(
            AgentAnswerRequest::try_from(unknown),
            Err(DecodeModelError::UnknownEnum("permission"))
        );
    }
}
