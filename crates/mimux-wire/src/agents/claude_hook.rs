//! Reads the JSON that Claude Code hands its hooks and status line on standard input, and writes
//! what a hook hands back.

use std::io::Read;

use mimux_models::{
    agents::{
        AGENT_QUESTION_OPTIONS_MAX, AGENT_QUESTIONS_MAX, AgentCacheTtl, AgentContextTokens,
        AgentContextUse, AgentConversationId, AgentEvent, AgentFailure, AgentPromptCache,
        AgentQuestion, AgentQuestions, AgentSessionEndReason, AgentSessionStartSource,
        AgentStatusLine, AgentStep, AgentSubagent, AgentSubagentId, AgentSubagentIdError,
        AgentSubagentIds, AgentSubagentType, AgentText, AgentTime, AgentToolName, AgentToolUseId,
        AgentTurnMessage, AgentWorkingDirectory,
    },
    claude_usage::{UsagePercent, UsageWindow, UsageWindows},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, value::RawValue};
use thiserror::Error;

/// Bounds the input read, which carries whole tool inputs such as a written file's content.
pub(super) const HOOK_INPUT_BYTES_MAX: u64 = 16 * 1024 * 1024;
/// The background task type `Stop` lists for a running subagent.
const SUBAGENT_TASK_TYPE: &str = "subagent";
const MICROS_PER_SECOND: i64 = 1_000_000;
const QUESTION_TOOL_NAME: &str = "AskUserQuestion";
/// The `SessionStart` source and `SessionEnd` reason of `/clear`, which Codex shares.
const CLEAR: &str = "clear";
/// The `UserPromptSubmit` source of code output Code Mode hands Claude, rather than a prompt.
const POLL_EVENT: &str = "poll_event";
const INPUT_REQUESTED_MESSAGE: &str = "Claude needs your input";
/// Code Mode's reason for stopping a script whose call the owner declined, which ends the turn
/// without a `Stop` hook.
const SCRIPT_STOPPED_BY_REFUSAL: &str = "refusal";
/// The `tool_input` fields that best summarize a call, in order of preference.
const STEP_SUMMARY_FIELDS: [&str; 10] = [
    "command",
    "file_path",
    "notebook_path",
    "path",
    "url",
    "query",
    "pattern",
    "description",
    "skill",
    "prompt",
];

#[derive(Debug, Error)]
pub enum ClaudeHookError {
    #[error("reading the hook input failed: {0}")]
    Unreadable(#[source] serde_json::Error),
    #[error("the hook input names no valid conversation")]
    InvalidConversation,
}

/// What one hook or status line run reports about its conversation.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ClaudeHookReport {
    pub conversation: AgentConversationId,
    /// The hook's `cwd`; the status line reports none.
    pub working_directory: Option<AgentWorkingDirectory>,
    pub event: AgentEvent,
}

#[derive(Deserialize)]
struct HookInput {
    session_id: String,
    hook_event_name: String,
    cwd: Option<String>,
    /// `SessionStart`'s `startup`, `resume`, `clear`, or `compact`; `UserPromptSubmit`'s
    /// `poll_event`.
    source: Option<String>,
    /// `SessionEnd`'s `clear`, `logout`, `prompt_input_exit`, or `other`.
    reason: Option<String>,
    tool_name: Option<String>,
    tool_input: Option<Value>,
    /// Kept unparsed: only a Code Mode script's is read, and a call's can carry a whole file.
    tool_response: Option<Box<RawValue>>,
    tool_use_id: Option<String>,
    is_interrupt: Option<bool>,
    notification_type: Option<String>,
    message: Option<Value>,
    error: Option<Value>,
    last_assistant_message: Option<Value>,
    /// Present only for a subagent's hooks.
    agent_id: Option<String>,
    /// The subagent's kind, such as `Explore`, with `agent_id`; also present without it in a
    /// session started as an agent, which this version does not read.
    agent_type: Option<String>,
    /// `MessageDisplay`'s flush of a message, counted from zero.
    index: Option<u64>,
    #[serde(rename = "final")]
    final_flush: Option<bool>,
    background_tasks: Option<Vec<BackgroundTask>>,
}

#[derive(Deserialize)]
struct BackgroundTask {
    id: String,
    #[serde(rename = "type")]
    kind: String,
}

#[derive(Deserialize)]
struct StatusLineInput {
    session_id: String,
    session_name: Option<String>,
    context_window: Option<ContextWindow>,
    prompt_cache: Option<PromptCacheInput>,
}

#[derive(Deserialize)]
struct ContextWindow {
    used_percentage: Option<f64>,
    total_input_tokens: Option<u64>,
}

#[derive(Deserialize)]
struct PromptCacheInput {
    warm: Option<bool>,
    ttl: Option<String>,
    /// Seconds since the Unix epoch.
    expires_at: Option<i64>,
}

/// What a `UserPromptSubmit` hook prints on standard output to add text to the prompt it ran
/// for.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClaudePromptContext<'a> {
    hook_specific_output: PromptContextOutput<'a>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct PromptContextOutput<'a> {
    hook_event_name: &'static str,
    additional_context: &'a str,
}

impl<'a> ClaudePromptContext<'a> {
    #[must_use]
    pub const fn new(additional_context: &'a str) -> Self {
        Self {
            hook_specific_output: PromptContextOutput {
                hook_event_name: "UserPromptSubmit",
                additional_context,
            },
        }
    }
}

/// Reads a hook's input. Returns `None` for events that report nothing.
pub fn decode_hook(input: impl Read) -> Result<Option<ClaudeHookReport>, ClaudeHookError> {
    let input: HookInput = serde_json::from_reader(input.take(HOOK_INPUT_BYTES_MAX))
        .map_err(ClaudeHookError::Unreadable)?;
    let conversation = AgentConversationId::try_new(input.session_id.clone())
        .map_err(|_| ClaudeHookError::InvalidConversation)?;
    let working_directory = working_directory(input.cwd.clone());
    Ok(hook_event(&input).map(|event| ClaudeHookReport {
        conversation,
        working_directory,
        event,
    }))
}

/// What submitted the prompt a `UserPromptSubmit` hook ran for.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ClaudePromptOrigin {
    User,
    /// Code Mode handed Claude the output of code that ran in the background.
    CodeOutput,
}

/// The prompt a `UserPromptSubmit` hook ran for.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ClaudePromptHook {
    pub conversation: AgentConversationId,
    pub origin: ClaudePromptOrigin,
}

#[derive(Deserialize)]
struct PromptHookInput {
    session_id: String,
    source: Option<String>,
}

/// Reads a `UserPromptSubmit` hook's input: its conversation and what submitted the prompt.
pub fn decode_prompt_hook(input: impl Read) -> Result<ClaudePromptHook, ClaudeHookError> {
    let input: PromptHookInput = serde_json::from_reader(input.take(HOOK_INPUT_BYTES_MAX))
        .map_err(ClaudeHookError::Unreadable)?;
    Ok(ClaudePromptHook {
        conversation: AgentConversationId::try_new(input.session_id)
            .map_err(|_| ClaudeHookError::InvalidConversation)?,
        origin: prompt_origin(input.source.as_deref()),
    })
}

fn prompt_origin(source: Option<&str>) -> ClaudePromptOrigin {
    if source == Some(POLL_EVENT) {
        ClaudePromptOrigin::CodeOutput
    } else {
        ClaudePromptOrigin::User
    }
}

/// A hook's `cwd`, unless it is not an absolute path.
pub(super) fn working_directory(cwd: Option<String>) -> Option<AgentWorkingDirectory> {
    cwd.and_then(|cwd| AgentWorkingDirectory::try_new(cwd).ok())
}

/// The subagent a hook's `agent_id` names, with the type its `agent_type` names, none for the
/// main thread. A call whose ID this version cannot read reports nothing rather than pass for the
/// main thread's; a type it cannot read leaves the subagent untyped.
pub(super) fn calling_subagent(
    agent_id: Option<&str>,
    agent_type: Option<&str>,
) -> Result<Option<AgentSubagent>, AgentSubagentIdError> {
    agent_id
        .map(|id| {
            AgentSubagentId::try_new(id.to_owned()).map(|id| AgentSubagent {
                id,
                agent_type: agent_type.and_then(AgentSubagentType::from_text),
            })
        })
        .transpose()
}

pub(super) fn session_start_source(source: Option<&str>) -> AgentSessionStartSource {
    if source == Some(CLEAR) {
        AgentSessionStartSource::Clear
    } else {
        AgentSessionStartSource::Other
    }
}

pub(super) fn session_end_reason(reason: Option<&str>) -> AgentSessionEndReason {
    if reason == Some(CLEAR) {
        AgentSessionEndReason::Clear
    } else {
        AgentSessionEndReason::Other
    }
}

/// Reads the status line's input. Returns `None` until Claude reports something it measures.
pub fn decode_status_line(input: impl Read) -> Result<Option<ClaudeHookReport>, ClaudeHookError> {
    let input: StatusLineInput = serde_json::from_reader(input.take(HOOK_INPUT_BYTES_MAX))
        .map_err(ClaudeHookError::Unreadable)?;
    let conversation = AgentConversationId::try_new(input.session_id)
        .map_err(|_| ClaudeHookError::InvalidConversation)?;
    let (context, context_tokens) = input.context_window.map_or((None, None), |window| {
        (
            window.used_percentage.and_then(context_use),
            window.total_input_tokens.map(AgentContextTokens::new),
        )
    });
    let status_line = AgentStatusLine {
        context,
        context_tokens,
        prompt_cache: input.prompt_cache.as_ref().and_then(prompt_cache),
        session_name: input.session_name.as_deref().and_then(AgentText::from_text),
    };
    if status_line == AgentStatusLine::default() {
        return Ok(None);
    }
    Ok(Some(ClaudeHookReport {
        conversation,
        working_directory: None,
        event: AgentEvent::StatusMeasured(status_line),
    }))
}

#[derive(Deserialize)]
struct StatusLineUsageInput {
    rate_limits: Option<RateLimitsInput>,
}

#[derive(Deserialize)]
struct RateLimitsInput {
    five_hour: Option<RateLimitInput>,
    seven_day: Option<RateLimitInput>,
}

#[derive(Deserialize)]
struct RateLimitInput {
    used_percentage: Option<f32>,
    /// Seconds since the Unix epoch.
    resets_at: Option<i64>,
}

/// Reads the plan usage of the session's account from the status line's input. Returns `None`
/// while Claude reports no window, as for a login without a plan or before its first response.
pub fn decode_status_line_usage(input: impl Read) -> Result<Option<UsageWindows>, ClaudeHookError> {
    let input: StatusLineUsageInput = serde_json::from_reader(input.take(HOOK_INPUT_BYTES_MAX))
        .map_err(ClaudeHookError::Unreadable)?;
    let Some(limits) = input.rate_limits else {
        return Ok(None);
    };
    let window = |limit: RateLimitInput| UsageWindow {
        used: limit
            .used_percentage
            .and_then(|percent| UsagePercent::try_new(percent).ok()),
        resets_at: limit
            .resets_at
            .and_then(|seconds| seconds.checked_mul(MICROS_PER_SECOND))
            .map(AgentTime::from_unix_micros),
    };
    let windows = UsageWindows {
        five_hour: limits.five_hour.map(window),
        seven_day: limits.seven_day.map(window),
    };
    Ok((windows != UsageWindows::default()).then_some(windows))
}

/// A warm cache's lifetime and expiry; a cold one, or one Claude has not dated, is none.
fn prompt_cache(cache: &PromptCacheInput) -> Option<AgentPromptCache> {
    if cache.warm != Some(true) {
        return None;
    }
    let ttl = match cache.ttl.as_deref()? {
        "5m" => AgentCacheTtl::FiveMinutes,
        "1h" => AgentCacheTtl::OneHour,
        _ => return None,
    };
    let expires_at = cache.expires_at?.checked_mul(MICROS_PER_SECOND)?;
    Some(AgentPromptCache {
        ttl,
        expires_at: AgentTime::from_unix_micros(expires_at),
    })
}

pub(super) fn context_use(percent: f64) -> Option<AgentContextUse> {
    let percent = percent.round();
    if !(0.0..=100.0).contains(&percent) {
        return None;
    }
    // The range check above keeps the rounded value within `u8`.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    AgentContextUse::try_new(percent as u8).ok()
}

fn hook_event(input: &HookInput) -> Option<AgentEvent> {
    let tool_use = || {
        input
            .tool_use_id
            .clone()
            .and_then(|id| AgentToolUseId::try_new(id).ok())
    };
    let questions = || {
        (input.tool_name.as_deref() == Some(QUESTION_TOOL_NAME))
            .then(|| input.tool_input.as_ref().and_then(questions))
            .flatten()
    };
    let by_subagent = input.agent_id.is_some();
    let calling = || calling_subagent(input.agent_id.as_deref(), input.agent_type.as_deref());
    let subagent = || {
        input
            .agent_id
            .clone()
            .and_then(|id| AgentSubagentId::try_new(id).ok())
    };
    Some(match input.hook_event_name.as_str() {
        "SessionStart" => AgentEvent::SessionStarted(session_start_source(input.source.as_deref())),
        "SessionEnd" => AgentEvent::SessionEnded(session_end_reason(input.reason.as_deref())),
        "UserPromptSubmit" => match prompt_origin(input.source.as_deref()) {
            ClaudePromptOrigin::User => AgentEvent::PromptSubmitted,
            ClaudePromptOrigin::CodeOutput => AgentEvent::CodeOutputDelivered,
        },
        "PreToolUse" => match questions() {
            Some(questions) => AgentEvent::QuestionsAsked {
                questions,
                tool_use: tool_use(),
            },
            None => AgentEvent::ToolStarted {
                step: step(input)?,
                tool_use: tool_use(),
                subagent: calling().ok()?,
            },
        },
        "PermissionRequest" => match questions() {
            Some(questions) => AgentEvent::QuestionsAsked {
                questions,
                tool_use: None,
            },
            None => AgentEvent::PermissionRequested(step(input)?),
        },
        "PostToolUse" => AgentEvent::ToolFinished {
            tool_use: tool_use(),
            interrupted: script_declined(input),
            subagent: calling().ok()?,
        },
        "PostToolUseFailure" => AgentEvent::ToolFinished {
            tool_use: tool_use(),
            interrupted: input.is_interrupt == Some(true),
            subagent: calling().ok()?,
        },
        // Every flush runs the hook; only a main-thread message's first and last report.
        "MessageDisplay" if !by_subagent => match (input.index, input.final_flush) {
            (_, Some(true)) => AgentEvent::AnswerFinished,
            (Some(0), _) => AgentEvent::AnswerStarted,
            _ => return None,
        },
        "SubagentStart" => AgentEvent::SubagentStarted(calling().ok()??),
        "SubagentStop" => AgentEvent::SubagentStopped(subagent()?),
        "Notification" => match input.notification_type.as_deref()? {
            "idle_prompt" => AgentEvent::Idle,
            "permission_prompt" | "elicitation_dialog" | "agent_needs_input" => {
                AgentEvent::InputRequested(
                    text_of(input.message.as_ref())
                        .or_else(|| AgentText::from_text(INPUT_REQUESTED_MESSAGE))?,
                )
            }
            _ => return None,
        },
        "Stop" => AgentEvent::TurnStopped {
            background_subagents: input.background_tasks.as_ref().map(|tasks| {
                AgentSubagentIds::from_ids(
                    tasks
                        .iter()
                        .filter(|task| task.kind == SUBAGENT_TASK_TYPE)
                        .filter_map(|task| AgentSubagentId::try_new(task.id.clone()).ok()),
                )
            }),
            message: turn_message(input.last_assistant_message.as_ref()),
        },
        "StopFailure" => AgentEvent::TurnFailed(AgentFailure {
            kind: text_of(input.error.as_ref()).or_else(|| AgentText::from_text("unknown"))?,
            message: text_of(input.last_assistant_message.as_ref()),
        }),
        _ => return None,
    })
}

#[derive(Deserialize)]
struct ScriptResponse {
    #[serde(rename = "stoppedBy")]
    stopped_by: Option<String>,
}

/// Whether a Code Mode script stopped because the owner declined one of its calls, as dismissing
/// its question dialog does.
fn script_declined(input: &HookInput) -> bool {
    let script = input
        .tool_name
        .as_deref()
        .and_then(AgentToolName::from_text)
        .is_some_and(|tool| tool.runs_code_mode_script());
    script
        && input
            .tool_response
            .as_deref()
            .and_then(|response| serde_json::from_str::<ScriptResponse>(response.get()).ok())
            .and_then(|response| response.stopped_by)
            .as_deref()
            == Some(SCRIPT_STOPPED_BY_REFUSAL)
}

/// A turn's final message, with its line breaks.
pub(super) fn turn_message(value: Option<&Value>) -> Option<AgentTurnMessage> {
    AgentTurnMessage::from_text(value?.as_str()?)
}

pub(super) fn text_of(value: Option<&Value>) -> Option<AgentText> {
    AgentText::from_text(value?.as_str()?)
}

fn step(input: &HookInput) -> Option<AgentStep> {
    let tool = AgentToolName::from_text(input.tool_name.as_deref()?)?;
    let summary = input.tool_input.as_ref().and_then(step_summary);
    Some(AgentStep { tool, summary })
}

/// The `tool_input` field that best summarizes a call.
pub(super) fn step_summary(tool_input: &Value) -> Option<AgentText> {
    STEP_SUMMARY_FIELDS
        .iter()
        .find_map(|field| text_of(tool_input.get(field)))
}

/// An `AskUserQuestion` call's questions, or none when any question or option falls outside what
/// an answer can type exactly, since answers count options to reach the dialog's fields.
fn questions(tool_input: &Value) -> Option<AgentQuestions> {
    let questions = tool_input.get("questions")?.as_array()?;
    if questions.len() > AGENT_QUESTIONS_MAX {
        return None;
    }
    let questions = questions
        .iter()
        .map(|question| {
            let options = question.get("options")?.as_array()?;
            if options.len() > AGENT_QUESTION_OPTIONS_MAX {
                return None;
            }
            let labels = options
                .iter()
                .map(|option| text_of(option.get("label")))
                .collect::<Option<Vec<_>>>()?;
            let descriptions = options
                .iter()
                .map(|option| text_of(option.get("description")))
                .collect();
            let option_previews = options.iter().any(|option| {
                option
                    .get("preview")
                    .and_then(Value::as_str)
                    .is_some_and(|preview| !preview.is_empty())
            });
            let asked = AgentQuestion::try_new(
                text_of(question.get("header")),
                text_of(question.get("question"))?,
                question.get("multiSelect").and_then(Value::as_bool) == Some(true),
                labels,
            )
            .and_then(|asked| asked.with_descriptions(descriptions))
            .ok()?;
            Some(if option_previews {
                asked.with_option_previews()
            } else {
                asked
            })
        })
        .collect::<Option<Vec<_>>>()?;
    AgentQuestions::try_new(questions).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decode(json: &str) -> Option<AgentEvent> {
        decode_hook(json.as_bytes())
            .unwrap()
            .map(|report| report.event)
    }

    fn hook(event: &str, fields: &str) -> String {
        format!(r#"{{"session_id":"conv-1","cwd":"/work","hook_event_name":"{event}"{fields}}}"#)
    }

    fn text(raw: &str) -> AgentText {
        AgentText::from_text(raw).unwrap()
    }

    fn step(tool: &str, summary: Option<&str>) -> AgentStep {
        AgentStep {
            tool: AgentToolName::from_text(tool).unwrap(),
            summary: summary.map(text),
        }
    }

    const QUESTION_INPUT: &str = r#","tool_name":"AskUserQuestion","tool_input":{"questions":[{"question":"Which approach?","header":"Approach","options":[{"label":"Shim","description":"Keep"},{"label":"Rewrite","description":"Start over"}],"multiSelect":false}]}"#;

    #[test]
    fn lifecycle_events_map_to_reports() {
        assert_eq!(
            decode(&hook("SessionStart", r#","source":"startup""#)),
            Some(AgentEvent::SessionStarted(AgentSessionStartSource::Other))
        );
        assert_eq!(
            decode(&hook("SessionStart", r#","source":"clear""#)),
            Some(AgentEvent::SessionStarted(AgentSessionStartSource::Clear))
        );
        assert_eq!(
            decode(&hook("UserPromptSubmit", r#","prompt":"go""#)),
            Some(AgentEvent::PromptSubmitted)
        );
        assert_eq!(
            decode(&hook(
                "UserPromptSubmit",
                r#","prompt":"output","source":"poll_event""#
            )),
            Some(AgentEvent::CodeOutputDelivered)
        );
        assert_eq!(
            decode(&hook("Stop", "")),
            Some(AgentEvent::TurnStopped {
                background_subagents: None,
                message: None,
            })
        );
        assert_eq!(
            decode(&hook(
                "Stop",
                r#","last_assistant_message":"Done.\n\nShould I start on step 1?""#
            )),
            Some(AgentEvent::TurnStopped {
                background_subagents: None,
                message: AgentTurnMessage::from_text("Done.\n\nShould I start on step 1?"),
            })
        );
        assert_eq!(
            decode(&hook("SessionEnd", r#","reason":"clear""#)),
            Some(AgentEvent::SessionEnded(AgentSessionEndReason::Clear))
        );
        assert_eq!(
            decode(&hook("SessionEnd", r#","reason":"prompt_input_exit""#)),
            Some(AgentEvent::SessionEnded(AgentSessionEndReason::Other))
        );
        assert_eq!(decode(&hook("PreCompact", "")), None);
        let report = decode_hook(hook("Stop", "").as_bytes()).unwrap().unwrap();
        assert_eq!(report.conversation.as_ref(), "conv-1");
        assert_eq!(
            report.working_directory.as_ref().map(AsRef::as_ref),
            Some("/work")
        );
        let relative = decode_hook(
            r#"{"session_id":"conv-1","cwd":"work","hook_event_name":"Stop"}"#.as_bytes(),
        )
        .unwrap()
        .unwrap();
        assert_eq!(relative.working_directory, None);
    }

    #[test]
    fn tool_calls_carry_their_summary_and_call() {
        assert_eq!(
            decode(&hook(
                "PreToolUse",
                r#","tool_name":"Bash","tool_input":{"command":"just test\n  -p upload","description":"Run"},"tool_use_id":"toolu_1""#
            )),
            Some(AgentEvent::ToolStarted {
                step: step("Bash", Some("just test -p upload")),
                tool_use: AgentToolUseId::try_new("toolu_1".to_owned()).ok(),
                subagent: None,
            })
        );
        assert_eq!(
            decode(&hook(
                "PermissionRequest",
                r#","tool_name":"Write","tool_input":{"file_path":"/work/a.txt","content":"x"},"permission_suggestions":[]"#
            )),
            Some(AgentEvent::PermissionRequested(step(
                "Write",
                Some("/work/a.txt")
            )))
        );
        assert_eq!(
            decode(&hook(
                "PreToolUse",
                r#","tool_name":"mcp__pwf__task_get","tool_input":{"id":7}"#
            )),
            Some(AgentEvent::ToolStarted {
                step: step("mcp__pwf__task_get", None),
                tool_use: None,
                subagent: None,
            })
        );
        assert_eq!(
            decode(&hook(
                "PostToolUseFailure",
                r#","tool_name":"Bash","tool_use_id":"toolu_1","error":"boom","is_interrupt":true"#
            )),
            Some(AgentEvent::ToolFinished {
                tool_use: AgentToolUseId::try_new("toolu_1".to_owned()).ok(),
                interrupted: true,
                subagent: None,
            })
        );
    }

    #[test]
    fn a_code_mode_script_stopped_by_a_declined_call_reports_an_interrupt() {
        let finished = |fields: &str| decode(&hook("PostToolUse", fields));
        let ended = |interrupted| {
            Some(AgentEvent::ToolFinished {
                tool_use: AgentToolUseId::try_new("toolu_s".to_owned()).ok(),
                interrupted,
                subagent: None,
            })
        };
        assert_eq!(
            finished(
                r#","tool_name":"REPL","tool_use_id":"toolu_s","tool_response":{"result":null,"error":"The user declined","stoppedBy":"refusal"}"#
            ),
            ended(true)
        );
        assert_eq!(
            finished(
                r#","tool_name":"REPL","tool_use_id":"toolu_s","tool_response":{"result":"[1]","stdout":""}"#
            ),
            ended(false)
        );
        assert_eq!(
            finished(
                r#","tool_name":"Bash","tool_use_id":"toolu_s","tool_response":{"stdout":"","stoppedBy":"refusal"}"#
            ),
            ended(false)
        );
        assert_eq!(
            finished(
                r#","tool_name":"Read","tool_use_id":"toolu_s","tool_response":"a file's text""#
            ),
            ended(false)
        );
    }

    #[test]
    fn questions_wait_from_their_call_or_permission_request() {
        let expected = AgentQuestions::try_new(vec![
            AgentQuestion::try_new(
                Some(text("Approach")),
                text("Which approach?"),
                false,
                vec![text("Shim"), text("Rewrite")],
            )
            .and_then(|question| {
                question.with_descriptions(vec![Some(text("Keep")), Some(text("Start over"))])
            })
            .unwrap(),
        ])
        .unwrap();
        assert_eq!(
            decode(&hook(
                "PreToolUse",
                &format!(r#"{QUESTION_INPUT},"tool_use_id":"toolu_q""#)
            )),
            Some(AgentEvent::QuestionsAsked {
                questions: expected.clone(),
                tool_use: AgentToolUseId::try_new("toolu_q".to_owned()).ok(),
            })
        );
        assert_eq!(
            decode(&hook("PermissionRequest", QUESTION_INPUT)),
            Some(AgentEvent::QuestionsAsked {
                questions: expected,
                tool_use: None,
            })
        );
    }

    #[test]
    fn questions_note_options_that_carry_previews() {
        let asked = decode(&hook(
            "PreToolUse",
            r#","tool_name":"AskUserQuestion","tool_input":{"questions":[{"question":"Which layout?","options":[{"label":"Grid","preview":"+--+\n|a |"},{"label":"List"}],"multiSelect":false},{"question":"Which size?","options":[{"label":"Small","preview":""}],"multiSelect":false}]}"#,
        ));
        let previews = match asked {
            Some(AgentEvent::QuestionsAsked { questions, .. }) => questions
                .as_slice()
                .iter()
                .map(AgentQuestion::has_option_previews)
                .collect(),
            _ => Vec::new(),
        };
        assert_eq!(previews, [true, false]);
    }

    #[test]
    fn notifications_report_idle_or_needed_input_only() {
        assert_eq!(
            decode(&hook(
                "Notification",
                r#","notification_type":"idle_prompt","message":"Claude is waiting""#
            )),
            Some(AgentEvent::Idle)
        );
        assert_eq!(
            decode(&hook(
                "Notification",
                r#","notification_type":"permission_prompt","message":"Claude needs your permission""#
            )),
            Some(AgentEvent::InputRequested(text(
                "Claude needs your permission"
            )))
        );
        assert_eq!(
            decode(&hook(
                "Notification",
                r#","notification_type":"elicitation_dialog""#
            )),
            Some(AgentEvent::InputRequested(text(INPUT_REQUESTED_MESSAGE)))
        );
        assert_eq!(
            decode(&hook(
                "Notification",
                r#","notification_type":"auth_success""#
            )),
            None
        );
    }

    #[test]
    fn failed_turns_carry_their_error_and_last_message() {
        assert_eq!(
            decode(&hook(
                "StopFailure",
                r#","error":"overloaded","error_details":{"status":529},"last_assistant_message":"API Error: 529""#
            )),
            Some(AgentEvent::TurnFailed(AgentFailure {
                kind: text("overloaded"),
                message: Some(text("API Error: 529")),
            }))
        );
        assert_eq!(
            decode(&hook("StopFailure", r#","error":{"type":"odd"}"#)),
            Some(AgentEvent::TurnFailed(AgentFailure {
                kind: text("unknown"),
                message: None,
            }))
        );
    }

    #[test]
    fn invalid_input_is_an_error() {
        assert!(matches!(
            decode_hook("not json".as_bytes()),
            Err(ClaudeHookError::Unreadable(_))
        ));
        assert!(matches!(
            decode_hook(r#"{"session_id":"a b","hook_event_name":"Stop"}"#.as_bytes()),
            Err(ClaudeHookError::InvalidConversation)
        ));
    }

    #[test]
    fn the_status_line_reports_context_use_once_known() {
        let status = |percentage: &str| {
            decode_status_line(
                format!(
                    r#"{{"session_id":"conv-1","model":{{"id":"m"}},"context_window":{{"used_percentage":{percentage},"context_window_size":200000}}}}"#
                )
                .as_bytes(),
            )
            .unwrap()
            .map(|report| report.event)
        };
        assert_eq!(
            status("41.6"),
            Some(AgentEvent::StatusMeasured(AgentStatusLine {
                context: AgentContextUse::try_new(42).ok(),
                ..AgentStatusLine::default()
            }))
        );
        assert_eq!(status("null"), None);
        assert_eq!(status("180"), None);
    }

    #[test]
    fn the_status_line_reports_its_accounts_usage_windows() {
        let usage = |rate_limits: &str| {
            decode_status_line_usage(
                format!(r#"{{"session_id":"conv-1","rate_limits":{rate_limits}}}"#).as_bytes(),
            )
            .unwrap()
        };
        let window = |percent: f32, resets_at: i64| UsageWindow {
            used: UsagePercent::try_new(percent).ok(),
            resets_at: Some(AgentTime::from_unix_micros(resets_at * 1_000_000)),
        };

        assert_eq!(
            usage(
                r#"{"five_hour":{"used_percentage":23.5,"resets_at":1792345678},"seven_day":{"used_percentage":41,"resets_at":1792800000},"spend_limit":{"used_percentage":3,"resets_at":1}}"#
            ),
            Some(UsageWindows {
                five_hour: Some(window(23.5, 1_792_345_678)),
                seven_day: Some(window(41.0, 1_792_800_000)),
            })
        );
        assert_eq!(
            usage(r#"{"seven_day":{"used_percentage":-2,"resets_at":1792800000}}"#),
            Some(UsageWindows {
                five_hour: None,
                seven_day: Some(UsageWindow {
                    used: None,
                    ..window(0.0, 1_792_800_000)
                }),
            })
        );
        assert_eq!(usage("{}"), None);
        assert_eq!(
            decode_status_line_usage(r#"{"session_id":"conv-1"}"#.as_bytes()).unwrap(),
            None
        );
    }

    #[test]
    fn the_status_line_reports_its_tokens_warm_cache_and_name() {
        let status = |cache: &str| {
            decode_status_line(
                format!(
                    r#"{{"session_id":"conv-1","session_name":"orchard","context_window":{{"total_input_tokens":150000,"used_percentage":null}},"prompt_cache":{cache}}}"#
                )
                .as_bytes(),
            )
            .unwrap()
            .map(|report| report.event)
        };
        let named = |prompt_cache| {
            Some(AgentEvent::StatusMeasured(AgentStatusLine {
                context: None,
                context_tokens: Some(AgentContextTokens::new(150_000)),
                prompt_cache,
                session_name: Some(text("orchard")),
            }))
        };
        assert_eq!(
            status(r#"{"warm":true,"ttl":"1h","expires_at":1792345678,"requests":4}"#),
            named(Some(AgentPromptCache {
                ttl: AgentCacheTtl::OneHour,
                expires_at: AgentTime::from_unix_micros(1_792_345_678_000_000),
            }))
        );
        assert_eq!(
            status(r#"{"warm":false,"ttl":"5m","expires_at":null}"#),
            named(None)
        );
        assert_eq!(
            status(r#"{"warm":true,"ttl":"24h","expires_at":1}"#),
            named(None)
        );
    }

    #[test]
    fn answers_and_subagents_report_from_the_hooks_that_bound_them() {
        let display = |fields: &str| decode(&hook("MessageDisplay", fields));
        assert_eq!(
            display(r#","turn_id":"t","message_id":"m","index":0,"final":false"#),
            Some(AgentEvent::AnswerStarted)
        );
        assert_eq!(display(r#","index":3,"final":false"#), None);
        assert_eq!(
            display(r#","index":0,"final":true"#),
            Some(AgentEvent::AnswerFinished)
        );
        assert_eq!(display(r#","index":0,"final":false,"agent_id":"a1""#), None);
        let subagent = |raw: &str| AgentSubagentId::try_new(raw.to_owned()).unwrap();
        let typed = |raw: &str, agent_type: Option<&str>| AgentSubagent {
            id: subagent(raw),
            agent_type: agent_type.and_then(AgentSubagentType::from_text),
        };
        assert_eq!(
            decode(&hook(
                "SubagentStart",
                r#","agent_id":"a1","agent_type":"Explore""#
            )),
            Some(AgentEvent::SubagentStarted(typed("a1", Some("Explore"))))
        );
        assert_eq!(
            decode(&hook(
                "SubagentStop",
                r#","agent_id":"a1","agent_type":"Explore","stop_hook_active":false"#
            )),
            Some(AgentEvent::SubagentStopped(subagent("a1")))
        );
        assert_eq!(
            decode(&hook(
                "Stop",
                r#","stop_hook_active":false,"background_tasks":[{"id":"a2","type":"subagent","status":"running","description":"Survey"},{"id":"b7","type":"shell","status":"running","description":"Build"}]"#
            )),
            Some(AgentEvent::TurnStopped {
                background_subagents: Some(AgentSubagentIds::from_ids([subagent("a2")])),
                message: None,
            })
        );
        assert_eq!(
            decode(&hook(
                "PreToolUse",
                r#","agent_id":"a2","agent_type":"general-purpose","tool_name":"Grep","tool_input":{"pattern":"fn"}"#
            )),
            Some(AgentEvent::ToolStarted {
                step: step("Grep", Some("fn")),
                tool_use: None,
                subagent: Some(typed("a2", Some("general-purpose"))),
            })
        );
        assert_eq!(
            decode(&hook(
                "PostToolUseFailure",
                r#","agent_id":"a2","tool_name":"Grep","tool_use_id":"toolu_2","is_interrupt":false"#
            )),
            Some(AgentEvent::ToolFinished {
                tool_use: AgentToolUseId::try_new("toolu_2".to_owned()).ok(),
                interrupted: false,
                subagent: Some(typed("a2", None)),
            })
        );
        // A subagent's call never passes for the main thread's.
        assert_eq!(
            decode(&hook(
                "PostToolUse",
                r#","agent_id":"not an id","tool_name":"Grep""#
            )),
            None
        );
    }
}
