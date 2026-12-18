use mimux_models::{
    RemoteHost, RemoteHostConnection, SessionName,
    agents::{
        AGENT_SUBAGENTS_MAX, AGENTS_MAX, AgentActivity, AgentActivityRevision, AgentAnswer,
        AgentCacheTtl, AgentContextTokens, AgentContextUse, AgentConversationId, AgentEvent,
        AgentFailure, AgentFreeAnswer, AgentHarness, AgentPending, AgentPromptCache, AgentQuestion,
        AgentQuestionAnswer, AgentQuestionAnswers, AgentQuestions, AgentReport,
        AgentSessionEndReason, AgentSessionStartSource, AgentStatus, AgentStatusLine,
        AgentStatuses, AgentStatusesChanges, AgentStep, AgentSubagent, AgentSubagentId,
        AgentSubagentIds, AgentSubagentType, AgentSummary, AgentSummaryState, AgentTask,
        AgentTaskId, AgentTaskIds, AgentTaskSummary, AgentText, AgentThreadKey, AgentTime,
        AgentToolName, AgentToolUseId, AgentTurnEnding, AgentTurnMessage, AgentTurnQuestion,
        AgentTurnQuestionOptions, AgentTurnQuestions, AgentTypedAnswer, AgentWorkingDirectory,
        AgentsSnapshot, AgentsSnapshotChanges, AgentsSummary, ClaudeHome, RemoteHostAgents,
        RemoteHostAgentsChange, RemoteHostAgentsObservation, RemoteHostAgentsObservationChange,
        thread_zones::AgentThreadCounts,
    },
    terminal_activity::TerminalPaneId,
};

use super::DecodeModelError;
use crate::{
    agents::session_environment::{AgentReportPanes, MultiplexerPane},
    pb,
};

/// A report from the panes its agent's environment names, which the server resolves to the pane
/// of the multiplexer it drives.
pub type AgentReportRequest = AgentReport<AgentReportPanes>;

/// An answer to an agent on this machine, or on a configured host.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AgentAnswerRequest {
    pub host: Option<RemoteHost>,
    pub thread: AgentThreadKey,
    pub revision: AgentActivityRevision,
    pub answer: AgentAnswer,
}

fn text(value: String, field: &'static str) -> Result<AgentText, DecodeModelError> {
    AgentText::try_new(value).map_err(|_| DecodeModelError::InvalidField(field))
}

pub(super) fn optional_text(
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

pub(super) fn conversation(value: String) -> Result<AgentConversationId, DecodeModelError> {
    AgentConversationId::try_new(value)
        .map_err(|_| DecodeModelError::InvalidField("conversation_id"))
}

pub(super) fn context(percent: u32) -> Result<AgentContextUse, DecodeModelError> {
    u8::try_from(percent)
        .ok()
        .and_then(|percent| AgentContextUse::try_new(percent).ok())
        .ok_or(DecodeModelError::InvalidField("context_used_percent"))
}

pub(super) fn subagent(
    value: String,
    field: &'static str,
) -> Result<AgentSubagentId, DecodeModelError> {
    AgentSubagentId::try_new(value).map_err(|_| DecodeModelError::InvalidField(field))
}

pub(super) fn subagent_type(
    value: String,
    field: &'static str,
) -> Result<AgentSubagentType, DecodeModelError> {
    AgentSubagentType::try_new(value).map_err(|_| DecodeModelError::InvalidField(field))
}

/// The subagent a tool call names, of `agent_type`. Earlier versions mark a subagent's call
/// without naming it, which this version refuses rather than read as the main thread's.
fn calling_subagent(
    by_subagent: bool,
    id: Option<String>,
    agent_type: Option<AgentSubagentType>,
    field: &'static str,
) -> Result<Option<AgentSubagent>, DecodeModelError> {
    match id {
        Some(id) => Ok(Some(AgentSubagent {
            id: subagent(id, field)?,
            agent_type,
        })),
        None if by_subagent => Err(DecodeModelError::MissingField(field)),
        None => Ok(None),
    }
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

pub(super) fn claude_home(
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
                    option_previews: question.has_option_previews(),
                    option_descriptions: question
                        .descriptions()
                        .iter()
                        .map(|description| description.as_ref().map_or_default(ToString::to_string))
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
            let asked = if question.option_previews {
                asked.with_option_previews()
            } else {
                asked
            };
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

impl From<pb::AgentSessionStarted> for AgentSessionStartSource {
    fn from(started: pb::AgentSessionStarted) -> Self {
        if started.after_clear {
            Self::Clear
        } else {
            Self::Other
        }
    }
}

impl From<pb::AgentSessionEnded> for AgentSessionEndReason {
    fn from(ended: pb::AgentSessionEnded) -> Self {
        if ended.cleared {
            Self::Clear
        } else {
            Self::Other
        }
    }
}

impl From<&AgentReportRequest> for pb::ReportAgentEventRequest {
    fn from(request: &AgentReportRequest) -> Self {
        use pb::report_agent_event_request::Event;

        let report = request;
        let event = match &report.event {
            AgentEvent::SessionStarted(source) => Event::SessionStarted(pb::AgentSessionStarted {
                after_clear: *source == AgentSessionStartSource::Clear,
            }),
            AgentEvent::PromptSubmitted => Event::PromptSubmitted(pb::AgentPromptSubmitted {}),
            AgentEvent::CodeOutputDelivered => {
                Event::CodeOutputDelivered(pb::AgentCodeOutputDelivered {})
            }
            AgentEvent::ToolStarted {
                step,
                tool_use,
                subagent,
            } => Event::ToolStarted(pb::AgentToolStarted {
                step: Some(step.into()),
                tool_use_id: tool_use.as_ref().map(|id| id.as_ref().to_owned()),
                by_subagent: subagent.is_some(),
                subagent_id: subagent
                    .as_ref()
                    .map(|subagent| subagent.id.as_ref().to_owned()),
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
                subagent,
            } => Event::ToolFinished(pb::AgentToolFinished {
                tool_use_id: tool_use.as_ref().map(|id| id.as_ref().to_owned()),
                interrupted: *interrupted,
                by_subagent: subagent.is_some(),
                subagent_id: subagent
                    .as_ref()
                    .map(|subagent| subagent.id.as_ref().to_owned()),
            }),
            AgentEvent::AnswerStarted => Event::AnswerStarted(pb::AgentAnswerStarted {}),
            AgentEvent::AnswerFinished => Event::AnswerFinished(pb::AgentAnswerFinished {}),
            AgentEvent::SubagentStarted(subagent) => {
                Event::SubagentStarted(subagent.id.as_ref().to_owned())
            }
            AgentEvent::SubagentStopped(id) => Event::SubagentStopped(id.as_ref().to_owned()),
            AgentEvent::Idle => Event::Idle(pb::AgentIdle {}),
            AgentEvent::InputRequested(message) => Event::InputRequested(message.to_string()),
            AgentEvent::TurnStopped {
                background_subagents,
                message,
            } => Event::TurnStopped(pb::AgentTurnStopped {
                background_subagent_ids: background_subagents
                    .iter()
                    .flat_map(AgentSubagentIds::as_slice)
                    .map(|id| id.as_ref().to_owned())
                    .collect(),
                background_listed: background_subagents.is_some(),
                message: message.as_ref().map(|message| message.as_ref().to_owned()),
            }),
            AgentEvent::TurnFailed(failure) => Event::TurnFailed(failure.into()),
            AgentEvent::SessionEnded(reason) => Event::SessionEnded(pb::AgentSessionEnded {
                cleared: *reason == AgentSessionEndReason::Clear,
            }),
            AgentEvent::StatusMeasured(status_line) => Event::StatusLine(status_line.into()),
        };
        let subagent_type = match &report.event {
            AgentEvent::ToolStarted { subagent, .. }
            | AgentEvent::ToolFinished { subagent, .. } => subagent
                .as_ref()
                .and_then(|subagent| subagent.agent_type.as_ref()),
            AgentEvent::SubagentStarted(subagent) => subagent.agent_type.as_ref(),
            _ => None,
        };
        let tmux = report.pane.tmux.as_ref();
        Self {
            conversation_id: report.thread.conversation.to_string(),
            tmux_socket_path: tmux.map_or_else(String::new, |pane| pane.server_socket.clone()),
            pane_id: tmux.map_or(0, |pane| pane.pane.get()),
            herdr_core_terminal: report.pane.herdr_core.as_ref().map(|terminal| {
                pb::HerdrCoreTerminal {
                    socket_path: terminal.server_socket.clone(),
                    terminal_id: terminal.pane.get(),
                }
            }),
            observed_at_unix_micros: report.observed_at.unix_micros(),
            task_ids: report
                .tasks
                .as_slice()
                .iter()
                .map(ToString::to_string)
                .collect(),
            claude_home: report.claude_home.as_ref().map(ToString::to_string),
            harness: encode_harness(report.thread.harness),
            working_directory: report.working_directory.as_ref().map(ToString::to_string),
            subagent_type: subagent_type.map(ToString::to_string),
            event: Some(event),
        }
    }
}

impl TryFrom<pb::ReportAgentEventRequest> for AgentReportRequest {
    type Error = DecodeModelError;

    fn try_from(request: pb::ReportAgentEventRequest) -> Result<Self, Self::Error> {
        let agent_type = request
            .subagent_type
            .map(|value| subagent_type(value, "subagent_type"))
            .transpose()?;
        let event = decode_report_event(
            request
                .event
                .ok_or(DecodeModelError::MissingField("event"))?,
            agent_type,
        )?;
        let tasks = request
            .task_ids
            .into_iter()
            .map(AgentTaskId::try_new)
            .collect::<Result<_, _>>()
            .ok()
            .and_then(|ids| AgentTaskIds::try_new(ids).ok())
            .ok_or(DecodeModelError::InvalidField("task_ids"))?;
        let tmux = (!request.tmux_socket_path.is_empty()).then(|| MultiplexerPane {
            server_socket: request.tmux_socket_path,
            pane: TerminalPaneId::new(request.pane_id),
        });
        let herdr_core = request.herdr_core_terminal.map(|terminal| MultiplexerPane {
            server_socket: terminal.socket_path,
            pane: TerminalPaneId::new(terminal.terminal_id),
        });
        Ok(Self {
            thread: AgentThreadKey {
                harness: decode_harness(request.harness),
                conversation: conversation(request.conversation_id)?,
            },
            pane: AgentReportPanes { tmux, herdr_core },
            observed_at: AgentTime::from_unix_micros(request.observed_at_unix_micros),
            tasks,
            claude_home: claude_home(request.claude_home, "claude_home")?,
            working_directory: request
                .working_directory
                .map(AgentWorkingDirectory::try_new)
                .transpose()
                .map_err(|_| DecodeModelError::InvalidField("working_directory"))?,
            event,
        })
    }
}

/// The event a report carries, whose subagent, if it names one, is of `agent_type`.
fn decode_report_event(
    event: pb::report_agent_event_request::Event,
    agent_type: Option<AgentSubagentType>,
) -> Result<AgentEvent, DecodeModelError> {
    use pb::report_agent_event_request::Event;

    Ok(match event {
        Event::SessionStarted(started) => AgentEvent::SessionStarted(started.into()),
        Event::PromptSubmitted(_) => AgentEvent::PromptSubmitted,
        Event::CodeOutputDelivered(_) => AgentEvent::CodeOutputDelivered,
        Event::ToolStarted(started) => AgentEvent::ToolStarted {
            step: decode_step(started.step)?,
            tool_use: tool_use(started.tool_use_id)?,
            subagent: calling_subagent(
                started.by_subagent,
                started.subagent_id,
                agent_type,
                "tool_started.subagent_id",
            )?,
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
            subagent: calling_subagent(
                finished.by_subagent,
                finished.subagent_id,
                agent_type,
                "tool_finished.subagent_id",
            )?,
        },
        Event::AnswerStarted(_) => AgentEvent::AnswerStarted,
        Event::AnswerFinished(_) => AgentEvent::AnswerFinished,
        Event::SubagentStarted(id) => AgentEvent::SubagentStarted(AgentSubagent {
            id: subagent(id, "subagent_started")?,
            agent_type,
        }),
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
            message: stopped
                .message
                .map(|message| {
                    AgentTurnMessage::try_new(message)
                        .map_err(|_| DecodeModelError::InvalidField("turn_stopped.message"))
                })
                .transpose()?,
        },
        Event::TurnFailed(failure) => AgentEvent::TurnFailed(decode_failure(failure)?),
        Event::SessionEnded(ended) => AgentEvent::SessionEnded(ended.into()),
        Event::ContextUsedPercent(percent) => AgentEvent::StatusMeasured(AgentStatusLine {
            context: Some(context(percent)?),
            ..AgentStatusLine::default()
        }),
        Event::StatusLine(status_line) => {
            AgentEvent::StatusMeasured(decode_status_line(status_line)?)
        }
    })
}

/// An activity's message, whichever message's `activity` field carries it.
pub(super) enum ActivityMessage {
    Working(pb::AgentWorking),
    Waiting(pb::AgentPending),
    Done(pb::AgentDone),
    Errored(pb::AgentFailure),
}

pub(super) fn encode_activity(activity: &AgentActivity) -> ActivityMessage {
    use pb::agent_pending::Request;

    match activity {
        AgentActivity::Working => ActivityMessage::Working(pb::AgentWorking {}),
        AgentActivity::Waiting(pending) => ActivityMessage::Waiting(pb::AgentPending {
            request: Some(match pending {
                AgentPending::Permission(step) => Request::Permission(step.into()),
                AgentPending::Questions(questions) => Request::Questions(questions.into()),
                AgentPending::Input(message) => Request::Input(message.to_string()),
            }),
        }),
        AgentActivity::Done(ending) => ActivityMessage::Done(pb::AgentDone {
            ending: match ending {
                None => pb::AgentTurnEnding::Unspecified,
                Some(AgentTurnEnding::Answered) => pb::AgentTurnEnding::Answered,
                Some(AgentTurnEnding::Aborted) => pb::AgentTurnEnding::Aborted,
            }
            .into(),
        }),
        AgentActivity::Errored(failure) => ActivityMessage::Errored(failure.into()),
    }
}

pub(super) fn decode_activity(
    activity: ActivityMessage,
) -> Result<AgentActivity, DecodeModelError> {
    use pb::agent_pending::Request;

    Ok(match activity {
        ActivityMessage::Working(_) => AgentActivity::Working,
        ActivityMessage::Waiting(pending) => AgentActivity::Waiting(
            match pending
                .request
                .ok_or(DecodeModelError::MissingField("activity.waiting"))?
            {
                Request::Permission(step) => AgentPending::Permission(decode_step(Some(step))?),
                Request::Questions(questions) => {
                    AgentPending::Questions(decode_questions(Some(questions))?)
                }
                Request::Input(message) => AgentPending::Input(text(message, "activity.input")?),
            },
        ),
        // An ending a later version names reads as none.
        ActivityMessage::Done(done) => {
            AgentActivity::Done(match pb::AgentTurnEnding::try_from(done.ending) {
                Ok(pb::AgentTurnEnding::Answered) => Some(AgentTurnEnding::Answered),
                Ok(pb::AgentTurnEnding::Aborted) => Some(AgentTurnEnding::Aborted),
                Ok(pb::AgentTurnEnding::Unspecified) | Err(_) => None,
            })
        }
        ActivityMessage::Errored(failure) => AgentActivity::Errored(decode_failure(failure)?),
    })
}

impl From<&AgentStatus> for pb::Agent {
    fn from(agent: &AgentStatus) -> Self {
        use pb::agent::Activity;

        let activity = match encode_activity(&agent.activity) {
            ActivityMessage::Working(working) => Activity::Working(working),
            ActivityMessage::Waiting(pending) => Activity::Waiting(pending),
            ActivityMessage::Done(done) => Activity::Done(done),
            ActivityMessage::Errored(failure) => Activity::Errored(failure),
        };
        Self {
            conversation_id: agent.thread.conversation.to_string(),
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
            live_subagent_types: agent
                .live_subagent_types
                .iter()
                .map(ToString::to_string)
                .collect(),
            prompt_cache: agent.prompt_cache.map(Into::into),
            context_tokens: agent.context_tokens.map(AgentContextTokens::get),
            title: agent.title.as_ref().map(ToString::to_string),
            claude_home: agent.claude_home.as_ref().map(ToString::to_string),
            harness: encode_harness(agent.thread.harness),
            silent_since_unix_micros: agent.silent_since.map(AgentTime::unix_micros),
            answer_typed_at_unix_micros: agent
                .typed_answer
                .map(|typed| typed.typed_at().unix_micros()),
            retrying: agent.retrying,
            turn_questions: agent
                .turn_questions
                .iter()
                .flat_map(AgentTurnQuestions::as_slice)
                .map(encode_turn_question)
                .collect(),
        }
    }
}

fn encode_turn_question(question: &AgentTurnQuestion) -> pb::AgentTurnQuestion {
    let kind = match question {
        AgentTurnQuestion::Confirmation(_) => pb::AgentTurnQuestionKind::Confirmation,
        AgentTurnQuestion::Choice { .. } => pb::AgentTurnQuestionKind::Choice,
        AgentTurnQuestion::Open(_) => pb::AgentTurnQuestionKind::Open,
    };
    pb::AgentTurnQuestion {
        kind: kind.into(),
        text: question.text().to_string(),
        options: question.options().iter().map(ToString::to_string).collect(),
    }
}

/// Reads a kind this version does not know as an open question.
fn decode_turn_questions(
    questions: Vec<pb::AgentTurnQuestion>,
) -> Result<Option<AgentTurnQuestions>, DecodeModelError> {
    const FIELD: &str = "agent.turn_questions";
    if questions.is_empty() {
        return Ok(None);
    }
    let questions = questions
        .into_iter()
        .map(|question| {
            let text = text(question.text, FIELD)?;
            Ok(
                match pb::AgentTurnQuestionKind::try_from(question.kind)
                    .unwrap_or(pb::AgentTurnQuestionKind::Open)
                {
                    pb::AgentTurnQuestionKind::Confirmation => {
                        AgentTurnQuestion::Confirmation(text)
                    }
                    pb::AgentTurnQuestionKind::Choice => AgentTurnQuestion::Choice {
                        text,
                        options: AgentTurnQuestionOptions::try_new(
                            question
                                .options
                                .into_iter()
                                .map(|option| self::text(option, FIELD))
                                .collect::<Result<_, _>>()?,
                        )
                        .map_err(|_| DecodeModelError::InvalidField(FIELD))?,
                    },
                    pb::AgentTurnQuestionKind::Open | pb::AgentTurnQuestionKind::Unspecified => {
                        AgentTurnQuestion::Open(text)
                    }
                },
            )
        })
        .collect::<Result<_, DecodeModelError>>()?;
    AgentTurnQuestions::try_new(questions)
        .map(Some)
        .map_err(|_| DecodeModelError::InvalidField(FIELD))
}

impl TryFrom<pb::Agent> for AgentStatus {
    type Error = DecodeModelError;

    fn try_from(agent: pb::Agent) -> Result<Self, Self::Error> {
        use pb::agent::Activity;

        let activity = decode_activity(
            match agent
                .activity
                .ok_or(DecodeModelError::MissingField("agent.activity"))?
            {
                Activity::Working(working) => ActivityMessage::Working(working),
                Activity::Waiting(pending) => ActivityMessage::Waiting(pending),
                Activity::Done(done) => ActivityMessage::Done(done),
                Activity::Errored(failure) => ActivityMessage::Errored(failure),
            },
        )?;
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
            thread: AgentThreadKey {
                harness: decode_harness(agent.harness),
                conversation: conversation(agent.conversation_id)?,
            },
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
            live_subagent_types: agent
                .live_subagent_types
                .into_iter()
                .take(AGENT_SUBAGENTS_MAX)
                .map(|value| subagent_type(value, "agent.live_subagent_types"))
                .collect::<Result<_, _>>()?,
            prompt_cache: decode_prompt_cache(agent.prompt_cache, "agent.prompt_cache")?,
            context_tokens: agent.context_tokens.map(AgentContextTokens::new),
            title: optional_text(agent.title, "agent.title")?,
            claude_home: claude_home(agent.claude_home, "agent.claude_home")?,
            silent_since: agent
                .silent_since_unix_micros
                .map(AgentTime::from_unix_micros),
            typed_answer: agent
                .answer_typed_at_unix_micros
                .map(|typed_at| AgentTypedAnswer::new(AgentTime::from_unix_micros(typed_at))),
            retrying: agent.retrying,
            turn_questions: decode_turn_questions(agent.turn_questions)?,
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

fn encode_observation(
    observation: &RemoteHostAgentsObservation,
) -> Option<pb::remote_host_agents::Observation> {
    use pb::remote_host_agents::Observation;

    match observation {
        RemoteHostAgentsObservation::Pending => None,
        RemoteHostAgentsObservation::Observed(agents) => {
            Some(Observation::Observed(pb::AgentList {
                agents: agents.as_slice().iter().map(Into::into).collect(),
            }))
        }
        RemoteHostAgentsObservation::Unreachable(reason) => {
            Some(Observation::Unreachable(reason.clone()))
        }
    }
}

impl From<&AgentsSnapshot> for pb::WatchAgentsResponse {
    fn from(snapshot: &AgentsSnapshot) -> Self {
        Self {
            agents: snapshot.local.as_slice().iter().map(Into::into).collect(),
            remote_hosts: snapshot
                .remote_hosts
                .iter()
                .map(|remote| pb::RemoteHostAgents {
                    host: remote.host.to_string(),
                    connection: Some(remote.connection.into()),
                    observation: encode_observation(&remote.observation),
                })
                .collect(),
            ..Self::default()
        }
    }
}

impl From<&AgentThreadKey> for pb::AgentThreadKey {
    fn from(thread: &AgentThreadKey) -> Self {
        Self {
            harness: encode_harness(thread.harness),
            conversation_id: thread.conversation.to_string(),
        }
    }
}

/// The conversations of `removed`, as earlier versions read them.
fn encode_removed_conversations(removed: &[AgentThreadKey]) -> Vec<String> {
    removed
        .iter()
        .map(|thread| thread.conversation.to_string())
        .collect()
}

impl From<&AgentsSnapshotChanges> for pb::WatchAgentsResponse {
    fn from(changes: &AgentsSnapshotChanges) -> Self {
        use pb::remote_host_agents::Observation;

        Self {
            agents: changes.local.upserted.iter().map(Into::into).collect(),
            remote_hosts: changes
                .remote_hosts
                .iter()
                .map(|remote| pb::RemoteHostAgents {
                    host: remote.host.to_string(),
                    connection: Some(remote.connection.into()),
                    observation: match &remote.observation {
                        RemoteHostAgentsObservationChange::Replaced(observation) => {
                            encode_observation(observation)
                        }
                        RemoteHostAgentsObservationChange::Changed(agents) => {
                            Some(Observation::Changed(pb::AgentListChanges {
                                agents: agents.upserted.iter().map(Into::into).collect(),
                                removed_conversation_ids: encode_removed_conversations(
                                    &agents.removed,
                                ),
                                removed_threads: agents.removed.iter().map(Into::into).collect(),
                            }))
                        }
                    },
                })
                .collect(),
            changes: true,
            removed_conversation_ids: encode_removed_conversations(&changes.local.removed),
            removed_threads: changes.local.removed.iter().map(Into::into).collect(),
            ..Self::default()
        }
    }
}

impl From<&AgentsSummary> for pb::WatchAgentsResponse {
    fn from(summary: &AgentsSummary) -> Self {
        Self {
            summary: Some(pb::AgentsSummary {
                counts: Some(pb::AgentThreadCounts {
                    needs_owner: u32::try_from(summary.counts().needs_owner).unwrap_or(u32::MAX),
                    to_review: u32::try_from(summary.counts().to_review).unwrap_or(u32::MAX),
                    working: u32::try_from(summary.counts().working).unwrap_or(u32::MAX),
                }),
                agents: summary
                    .agents()
                    .iter()
                    .map(|agent| pb::AgentSummary {
                        host: agent.host.as_ref().map(ToString::to_string),
                        session_name: agent.session.to_string(),
                        state: pb::AgentSummaryState::from(agent.state).into(),
                    })
                    .collect(),
                unreachable_hosts: summary
                    .unreachable_hosts()
                    .iter()
                    .map(|(host, reason)| pb::UnreachableHostAgents {
                        host: host.to_string(),
                        reason: reason.clone(),
                    })
                    .collect(),
            }),
            ..Self::default()
        }
    }
}

impl From<AgentSummaryState> for pb::AgentSummaryState {
    fn from(state: AgentSummaryState) -> Self {
        match state {
            AgentSummaryState::Working => Self::Working,
            AgentSummaryState::Delegating => Self::Delegating,
            AgentSummaryState::Done => Self::Done,
            AgentSummaryState::Waiting => Self::Waiting,
            AgentSummaryState::Failed => Self::Failed,
        }
    }
}

impl TryFrom<pb::AgentsSummary> for AgentsSummary {
    type Error = DecodeModelError;

    fn try_from(summary: pb::AgentsSummary) -> Result<Self, Self::Error> {
        let agents = summary
            .agents
            .into_iter()
            .map(|agent| {
                let state = match pb::AgentSummaryState::try_from(agent.state) {
                    Ok(pb::AgentSummaryState::Working) => AgentSummaryState::Working,
                    Ok(pb::AgentSummaryState::Delegating) => AgentSummaryState::Delegating,
                    Ok(pb::AgentSummaryState::Done) => AgentSummaryState::Done,
                    Ok(pb::AgentSummaryState::Waiting) => AgentSummaryState::Waiting,
                    Ok(pb::AgentSummaryState::Failed) => AgentSummaryState::Failed,
                    Ok(pb::AgentSummaryState::Unspecified) | Err(_) => {
                        return Err(DecodeModelError::UnknownEnum("summary.agents.state"));
                    }
                };
                Ok(AgentSummary {
                    host: agent.host.map(decode_host).transpose()?,
                    session: SessionName::try_new(agent.session_name)
                        .map_err(|_| DecodeModelError::InvalidField("summary.agents.session"))?,
                    state,
                })
            })
            .collect::<Result<_, DecodeModelError>>()?;
        let unreachable_hosts = summary
            .unreachable_hosts
            .into_iter()
            .map(|unreachable| Ok((decode_host(unreachable.host)?, unreachable.reason)))
            .collect::<Result<_, DecodeModelError>>()?;
        let counts = summary
            .counts
            .map(|counts| {
                Ok::<_, DecodeModelError>(AgentThreadCounts {
                    needs_owner: usize::try_from(counts.needs_owner).map_err(|_| {
                        DecodeModelError::InvalidField("summary.counts.needs_owner")
                    })?,
                    to_review: usize::try_from(counts.to_review)
                        .map_err(|_| DecodeModelError::InvalidField("summary.counts.to_review"))?,
                    working: usize::try_from(counts.working)
                        .map_err(|_| DecodeModelError::InvalidField("summary.counts.working"))?,
                })
            })
            .transpose()?;
        AgentsSummary::try_new(agents, unreachable_hosts, counts)
            .map_err(|_| DecodeModelError::InvalidField("summary.agents"))
    }
}

fn decode_host(host: String) -> Result<RemoteHost, DecodeModelError> {
    RemoteHost::try_new(host).map_err(|_| DecodeModelError::InvalidField("remote_hosts.host"))
}

fn decode_connection(
    connection: Option<pb::RemoteHostConnection>,
) -> Result<RemoteHostConnection, DecodeModelError> {
    Ok(connection
        .map(RemoteHostConnection::try_from)
        .transpose()?
        .unwrap_or_default())
}

/// The threads that left. Earlier versions name only their conversations, which this version
/// removes in every harness.
fn decode_removed(
    threads: Vec<pb::AgentThreadKey>,
    conversations: Vec<String>,
) -> Result<Vec<AgentThreadKey>, DecodeModelError> {
    if threads.len() > AGENTS_MAX || conversations.len() > AGENTS_MAX {
        return Err(DecodeModelError::InvalidField("removed_threads"));
    }
    if !threads.is_empty() {
        return threads
            .into_iter()
            .map(|thread| {
                Ok(AgentThreadKey {
                    harness: decode_harness(thread.harness),
                    conversation: AgentConversationId::try_new(thread.conversation_id)
                        .map_err(|_| DecodeModelError::InvalidField("removed_threads"))?,
                })
            })
            .collect();
    }
    let mut removed = Vec::new();
    for conversation in conversations {
        let conversation = AgentConversationId::try_new(conversation)
            .map_err(|_| DecodeModelError::InvalidField("removed_conversation_ids"))?;
        removed.extend(AgentHarness::ALL.map(|harness| AgentThreadKey {
            harness,
            conversation: conversation.clone(),
        }));
    }
    Ok(removed)
}

fn decode_upserted(agents: Vec<pb::Agent>) -> Result<Vec<AgentStatus>, DecodeModelError> {
    if agents.len() > AGENTS_MAX {
        return Err(DecodeModelError::InvalidField("agents"));
    }
    agents.into_iter().map(AgentStatus::try_from).collect()
}

impl TryFrom<pb::WatchAgentsResponse> for AgentsSnapshot {
    type Error = DecodeModelError;

    fn try_from(response: pb::WatchAgentsResponse) -> Result<Self, Self::Error> {
        use pb::remote_host_agents::Observation;

        if response.changes {
            return Err(DecodeModelError::InvalidField("changes"));
        }
        Ok(Self {
            local: decode_statuses(response.agents)?,
            remote_hosts: response
                .remote_hosts
                .into_iter()
                .map(|remote| {
                    Ok(RemoteHostAgents {
                        host: decode_host(remote.host)?,
                        connection: decode_connection(remote.connection)?,
                        observation: match remote.observation {
                            None => RemoteHostAgentsObservation::Pending,
                            Some(Observation::Observed(list)) => {
                                RemoteHostAgentsObservation::Observed(decode_statuses(list.agents)?)
                            }
                            Some(Observation::Unreachable(reason)) => {
                                RemoteHostAgentsObservation::Unreachable(reason)
                            }
                            Some(Observation::Changed(_)) => {
                                return Err(DecodeModelError::InvalidField("remote_hosts.changed"));
                            }
                        },
                    })
                })
                .collect::<Result<_, DecodeModelError>>()?,
        })
    }
}

impl TryFrom<pb::WatchAgentsResponse> for AgentsSnapshotChanges {
    type Error = DecodeModelError;

    fn try_from(response: pb::WatchAgentsResponse) -> Result<Self, Self::Error> {
        use pb::remote_host_agents::Observation;

        Ok(Self {
            local: AgentStatusesChanges {
                upserted: decode_upserted(response.agents)?,
                removed: decode_removed(
                    response.removed_threads,
                    response.removed_conversation_ids,
                )?,
            },
            remote_hosts: response
                .remote_hosts
                .into_iter()
                .map(|remote| {
                    let observation = match remote.observation {
                        None => RemoteHostAgentsObservationChange::Replaced(
                            RemoteHostAgentsObservation::Pending,
                        ),
                        Some(Observation::Observed(list)) => {
                            RemoteHostAgentsObservationChange::Replaced(
                                RemoteHostAgentsObservation::Observed(decode_statuses(
                                    list.agents,
                                )?),
                            )
                        }
                        Some(Observation::Unreachable(reason)) => {
                            RemoteHostAgentsObservationChange::Replaced(
                                RemoteHostAgentsObservation::Unreachable(reason),
                            )
                        }
                        Some(Observation::Changed(changes)) => {
                            RemoteHostAgentsObservationChange::Changed(AgentStatusesChanges {
                                upserted: decode_upserted(changes.agents)?,
                                removed: decode_removed(
                                    changes.removed_threads,
                                    changes.removed_conversation_ids,
                                )?,
                            })
                        }
                    };
                    Ok(RemoteHostAgentsChange {
                        host: decode_host(remote.host)?,
                        connection: decode_connection(remote.connection)?,
                        observation,
                    })
                })
                .collect::<Result<_, DecodeModelError>>()?,
        })
    }
}

/// The snapshot `response` leaves a follower holding `previous`, the snapshot its stream's
/// earlier responses built: a complete response replaces it and a changes response changes it.
pub fn follow_agents(
    previous: Option<&AgentsSnapshot>,
    response: pb::WatchAgentsResponse,
) -> Result<AgentsSnapshot, DecodeModelError> {
    if !response.changes {
        return AgentsSnapshot::try_from(response);
    }
    let previous = previous.ok_or(DecodeModelError::InvalidField("changes"))?;
    previous
        .with_changes(AgentsSnapshotChanges::try_from(response)?)
        .map_err(|_| DecodeModelError::InvalidField("changes"))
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
            conversation_id: request.thread.conversation.to_string(),
            harness: encode_harness(request.thread.harness),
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
            thread: AgentThreadKey {
                harness: decode_harness(request.harness),
                conversation: conversation(request.conversation_id)?,
            },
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
            thread: AgentThreadKey {
                harness: AgentHarness::ClaudeCode,
                conversation: AgentConversationId::try_new("conversation".to_owned()).unwrap(),
            },
            pane: TerminalPaneId::new(4),
            observed_at: AgentTime::from_unix_micros(at),
            tasks: AgentTaskIds::try_new(vec![AgentTaskId::try_new("MUX-1".to_owned()).unwrap()])
                .unwrap(),
            claude_home: ClaudeHome::try_new("/home/ana/.claude-work".to_owned()).ok(),
            working_directory: AgentWorkingDirectory::try_new("/work/orchard".to_owned()).ok(),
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
            .unwrap()
            .with_option_previews(),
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
        let typed = AgentSubagent {
            id: subagent.clone(),
            agent_type: AgentSubagentType::from_text("Explore"),
        };
        let untyped = AgentSubagent {
            id: subagent.clone(),
            agent_type: None,
        };
        let events = [
            AgentEvent::SessionStarted(AgentSessionStartSource::Other),
            AgentEvent::SessionStarted(AgentSessionStartSource::Clear),
            AgentEvent::PromptSubmitted,
            AgentEvent::CodeOutputDelivered,
            AgentEvent::ToolStarted {
                step: step.clone(),
                tool_use: tool_use.clone(),
                subagent: Some(typed.clone()),
            },
            AgentEvent::PermissionRequested(step),
            AgentEvent::QuestionsAsked {
                questions: questions(),
                tool_use: None,
            },
            AgentEvent::ToolFinished {
                tool_use: tool_use.clone(),
                interrupted: true,
                subagent: None,
            },
            AgentEvent::ToolFinished {
                tool_use,
                interrupted: false,
                subagent: Some(untyped.clone()),
            },
            AgentEvent::AnswerStarted,
            AgentEvent::AnswerFinished,
            AgentEvent::SubagentStarted(typed),
            AgentEvent::SubagentStarted(untyped),
            AgentEvent::SubagentStopped(subagent.clone()),
            AgentEvent::Idle,
            AgentEvent::InputRequested(agent_text("Claude needs your permission")),
            AgentEvent::TurnStopped {
                background_subagents: None,
                message: AgentTurnMessage::from_text("Done.\n\n- Keep it?\n\nShall I go on?"),
            },
            AgentEvent::TurnStopped {
                background_subagents: Some(AgentSubagentIds::from_ids([subagent])),
                message: None,
            },
            AgentEvent::TurnStopped {
                background_subagents: Some(AgentSubagentIds::default()),
                message: None,
            },
            AgentEvent::TurnFailed(AgentFailure {
                kind: agent_text("overloaded"),
                message: None,
            }),
            AgentEvent::SessionEnded(AgentSessionEndReason::Other),
            AgentEvent::SessionEnded(AgentSessionEndReason::Clear),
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
            let request = report(7, event).with_pane(AgentReportPanes {
                tmux: Some(MultiplexerPane {
                    server_socket: "/tmp/tmux-1000/default".to_owned(),
                    pane: TerminalPaneId::new(7),
                }),
                herdr_core: Some(MultiplexerPane {
                    server_socket: "/run/user/1000/herdr-core/default.sock".to_owned(),
                    pane: TerminalPaneId::new(20),
                }),
            });
            let encoded = pb::ReportAgentEventRequest::from(&request);
            assert_eq!(AgentReportRequest::try_from(encoded), Ok(request.clone()));
            for panes in [
                AgentReportPanes::tmux("/tmp/tmux-1000/default", TerminalPaneId::new(0)),
                AgentReportPanes::herdr_core("/run/hc.sock", TerminalPaneId::new(3)),
                AgentReportPanes::default(),
            ] {
                let request = request.clone().with_pane(panes);
                let encoded = pb::ReportAgentEventRequest::from(&request);
                assert_eq!(AgentReportRequest::try_from(encoded), Ok(request));
            }
        }
    }

    #[test]
    fn reports_reject_invalid_fields() {
        let request = report(
            1,
            AgentEvent::SessionStarted(AgentSessionStartSource::Other),
        )
        .with_pane(AgentReportPanes::default());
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
            AgentReportRequest::try_from(encoded.clone()),
            Err(DecodeModelError::InvalidField("task_ids"))
        );
        encoded.task_ids.clear();
        encoded.working_directory = Some("relative".to_owned());
        assert_eq!(
            AgentReportRequest::try_from(encoded),
            Err(DecodeModelError::InvalidField("working_directory"))
        );
    }

    #[test]
    fn an_earlier_versions_unnamed_subagent_call_is_refused_rather_than_read_as_the_main_threads() {
        let mut encoded = pb::ReportAgentEventRequest::from(
            &report(1, AgentEvent::PromptSubmitted).with_pane(AgentReportPanes::default()),
        );
        encoded.event = Some(pb::report_agent_event_request::Event::ToolFinished(
            pb::AgentToolFinished {
                tool_use_id: None,
                interrupted: false,
                by_subagent: true,
                subagent_id: None,
            },
        ));
        assert_eq!(
            AgentReportRequest::try_from(encoded),
            Err(DecodeModelError::MissingField("tool_finished.subagent_id"))
        );
    }

    #[test]
    fn an_earlier_versions_removed_conversations_leave_in_every_harness() {
        let thread = |harness, raw: &str| AgentThreadKey {
            harness,
            conversation: AgentConversationId::try_new(raw.to_owned()).unwrap(),
        };
        let changes = AgentsSnapshotChanges {
            local: AgentStatusesChanges {
                upserted: Vec::new(),
                removed: vec![thread(AgentHarness::Codex, "c")],
            },
            remote_hosts: Vec::new(),
        };
        let mut encoded = pb::WatchAgentsResponse::from(&changes);
        assert_eq!(encoded.removed_conversation_ids, ["c"]);
        assert_eq!(
            AgentsSnapshotChanges::try_from(encoded.clone()),
            Ok(changes)
        );
        encoded.removed_threads.clear();
        assert_eq!(
            AgentsSnapshotChanges::try_from(encoded).map(|changes| changes.local.removed),
            Ok(vec![
                thread(AgentHarness::ClaudeCode, "c"),
                thread(AgentHarness::Codex, "c"),
            ])
        );
    }

    #[test]
    fn snapshots_changes_and_summaries_round_trip_with_every_activity_and_host_observation() {
        let mut registry = AgentRegistry::default();
        registry.apply(report(1, AgentEvent::PromptSubmitted));
        registry.apply(report(
            2,
            AgentEvent::QuestionsAsked {
                questions: questions(),
                tool_use: None,
            },
        ));
        registry.observe_panes(
            &[AgentPaneObservation {
                pane: TerminalPaneId::new(4),
                session: SessionName::try_new("mimux".to_owned()).unwrap(),
                foreground: TerminalForeground::from_process_name("claude"),
                codex_action_required: false,
            }],
            AgentTime::from_unix_micros(3),
        );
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
                    connection: RemoteHostConnection::try_new(
                        Some(mimux_models::RemoteHostTime::from_unix_millis(1_000)),
                        None,
                        None,
                    )
                    .unwrap(),
                    host: host("gus"),
                    observation: RemoteHostAgentsObservation::Observed(registry.statuses()),
                },
                RemoteHostAgents {
                    connection: RemoteHostConnection::default(),
                    host: host("pending"),
                    observation: RemoteHostAgentsObservation::Pending,
                },
                RemoteHostAgents {
                    connection: RemoteHostConnection::try_new(
                        Some(mimux_models::RemoteHostTime::from_unix_millis(1_000)),
                        Some(mimux_models::RemoteHostTime::from_unix_millis(2_000)),
                        None,
                    )
                    .unwrap(),
                    host: host("gone"),
                    observation: RemoteHostAgentsObservation::Unreachable("timeout".to_owned()),
                },
            ],
        };
        assert_eq!(snapshot.local.as_slice().len(), 1);
        let encoded = pb::WatchAgentsResponse::from(&snapshot);
        assert_eq!(AgentsSnapshot::try_from(encoded), Ok(snapshot.clone()));

        registry.apply(report(3, AgentEvent::PromptSubmitted));
        let mut following = snapshot.clone();
        following.local = registry.statuses();
        following.remote_hosts[1].observation =
            RemoteHostAgentsObservation::Observed(registry.statuses());
        following.remote_hosts[0].observation =
            RemoteHostAgentsObservation::Observed(AgentStatuses::default());
        let changes = AgentsSnapshotChanges::between(&snapshot, &following);
        let encoded = pb::WatchAgentsResponse::from(&changes);
        assert!(encoded.changes);
        assert_eq!(
            encoded.remote_hosts.len(),
            2,
            "the unchanged host is left out"
        );
        assert_eq!(
            follow_agents(Some(&snapshot), encoded.clone()),
            Ok(following.clone())
        );
        assert!(
            follow_agents(None, encoded.clone()).is_err(),
            "changes need the snapshot they change"
        );
        assert!(AgentsSnapshot::try_from(encoded).is_err());
        assert_eq!(
            follow_agents(Some(&following), pb::WatchAgentsResponse::from(&snapshot)),
            Ok(snapshot),
            "a complete response replaces whatever the follower held"
        );

        let summary = AgentsSummary::new(&following, None);
        let encoded = pb::WatchAgentsResponse::from(&summary);
        assert_eq!(
            AgentsSummary::try_from(encoded.summary.unwrap()),
            Ok(summary)
        );
    }

    #[test]
    fn summary_counts_round_trip_separately_from_marks_and_older_summaries_count_live_agents() {
        let agents = vec![AgentSummary {
            host: None,
            session: SessionName::try_new("harbor".to_owned()).unwrap(),
            state: AgentSummaryState::Done,
        }];
        let counts = AgentThreadCounts {
            needs_owner: 0,
            to_review: 3,
            working: 0,
        };
        let summary = AgentsSummary::try_new(agents, Vec::new(), Some(counts)).unwrap();
        let mut encoded = pb::WatchAgentsResponse::from(&summary).summary.unwrap();
        assert_eq!(AgentsSummary::try_from(encoded.clone()).unwrap(), summary);
        encoded.counts = None;
        let older = AgentsSummary::try_from(encoded).unwrap();
        assert_eq!(older.counts().to_review, 1);
        assert_eq!(older.agents(), summary.agents());
    }

    #[test]
    fn agent_hosts_decode_legacy_contact_and_reject_invalid_outage_history() {
        let response = |connection| pb::WatchAgentsResponse {
            agents: Vec::new(),
            remote_hosts: vec![pb::RemoteHostAgents {
                host: "gus".to_owned(),
                connection,
                observation: None,
            }],
            ..pb::WatchAgentsResponse::default()
        };
        let previous = AgentsSnapshot::try_from(response(None)).unwrap();
        assert_eq!(
            previous.remote_hosts[0].connection,
            RemoteHostConnection::default()
        );
        for (last_seen_unix_millis, disconnected_since_unix_millis) in
            [(None, Some(1)), (Some(2), Some(1))]
        {
            assert_eq!(
                AgentsSnapshot::try_from(response(Some(pb::RemoteHostConnection {
                    unavailable_since_unix_millis: None,
                    last_seen_unix_millis,
                    disconnected_since_unix_millis,
                    last_sleep: None,
                }))),
                Err(DecodeModelError::InvalidField("remote_hosts.connection"))
            );
        }
    }

    #[test]
    fn agents_round_trip_their_signals_and_read_a_previous_versions_without_them() {
        let mut registry = AgentRegistry::default();
        registry.apply(report(1, AgentEvent::PromptSubmitted));
        registry.observe_panes(
            &[AgentPaneObservation {
                pane: TerminalPaneId::new(4),
                session: SessionName::try_new("mimux".to_owned()).unwrap(),
                foreground: TerminalForeground::from_process_name("claude"),
                codex_action_required: false,
            }],
            AgentTime::from_unix_micros(3),
        );
        let mut agent = registry.statuses().into_vec().remove(0);
        agent.activity = AgentActivity::Done(Some(AgentTurnEnding::Aborted));
        agent.running_tool = AgentToolName::from_text("Agent");
        agent.answering = true;
        agent.live_subagents = 2;
        agent.live_subagent_types = AgentSubagentType::from_text("Explore")
            .into_iter()
            .collect();
        agent.prompt_cache = Some(AgentPromptCache {
            ttl: AgentCacheTtl::OneHour,
            expires_at: AgentTime::from_unix_micros(5),
        });
        agent.context_tokens = Some(AgentContextTokens::new(150_000));
        agent.title = AgentText::from_text("orchard");
        agent.thread.harness = AgentHarness::Codex;
        agent.typed_answer = Some(AgentTypedAnswer::new(AgentTime::from_unix_micros(6)));
        agent.retrying = true;
        agent.turn_questions = Some(turn_questions());
        let encoded = pb::Agent::from(&agent);
        assert_eq!(AgentStatus::try_from(encoded.clone()), Ok(agent.clone()));

        let previous = pb::Agent {
            running_tool: None,
            answering: false,
            live_subagents: 0,
            live_subagent_types: Vec::new(),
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
        assert_eq!(read.thread.harness, AgentHarness::ClaudeCode);
    }

    fn turn_questions() -> AgentTurnQuestions {
        AgentTurnQuestions::try_new(vec![
            AgentTurnQuestion::Open(agent_text("Should old versions be pruned?")),
            AgentTurnQuestion::Choice {
                text: agent_text("Which store?"),
                options: AgentTurnQuestionOptions::try_new(vec![
                    agent_text("SQLite"),
                    agent_text("Files"),
                ])
                .unwrap(),
            },
            AgentTurnQuestion::Confirmation(agent_text("Should I start on step 1?")),
        ])
        .unwrap()
    }

    #[test]
    fn turn_questions_read_an_unknown_kind_as_open_and_refuse_a_choice_without_options() {
        let mut encoded = pb::Agent::from(&AgentStatus {
            turn_questions: Some(turn_questions()),
            ..status_fixture()
        });
        encoded.turn_questions[0].kind = 99;
        let read = AgentStatus::try_from(encoded.clone()).unwrap();
        assert_eq!(
            read.turn_questions.unwrap().as_slice()[0],
            AgentTurnQuestion::Open(agent_text("Should old versions be pruned?"))
        );
        encoded.turn_questions[1].options.truncate(1);
        assert_eq!(
            AgentStatus::try_from(encoded),
            Err(DecodeModelError::InvalidField("agent.turn_questions"))
        );
    }

    fn status_fixture() -> AgentStatus {
        let mut registry = AgentRegistry::default();
        registry.apply(report(1, AgentEvent::PromptSubmitted));
        registry.observe_panes(
            &[AgentPaneObservation {
                pane: TerminalPaneId::new(4),
                session: SessionName::try_new("mimux".to_owned()).unwrap(),
                foreground: TerminalForeground::from_process_name("claude"),
                codex_action_required: false,
            }],
            AgentTime::from_unix_micros(3),
        );
        registry.statuses().into_vec().remove(0)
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
                thread: AgentThreadKey {
                    harness: AgentHarness::Codex,
                    conversation: AgentConversationId::try_new("c".to_owned()).unwrap(),
                },
                revision: AgentActivityRevision::new(9),
                answer,
            };
            let encoded = pb::AnswerAgentRequest::from(&request);
            assert_eq!(AgentAnswerRequest::try_from(encoded), Ok(request));
        }
        let unknown = pb::AnswerAgentRequest {
            host: None,
            conversation_id: "c".to_owned(),
            harness: pb::AgentHarness::Unspecified.into(),
            activity_revision: 0,
            answer: Some(pb::answer_agent_request::Answer::Permission(0)),
        };
        assert_eq!(
            AgentAnswerRequest::try_from(unknown),
            Err(DecodeModelError::UnknownEnum("permission"))
        );
    }
}
