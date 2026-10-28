//! Reads the JSON that Claude Code hands its hooks and status line on standard input.

use std::io::Read;

use mimux_models::agents::{
    AGENT_QUESTION_OPTIONS_MAX, AGENT_QUESTIONS_MAX, AgentContextUse, AgentConversationId,
    AgentEvent, AgentFailure, AgentQuestion, AgentQuestions, AgentStep, AgentText, AgentToolName,
    AgentToolUseId,
};
use serde::Deserialize;
use serde_json::Value;
use thiserror::Error;

/// Bounds the input read, which carries whole tool inputs such as a written file's content.
const HOOK_INPUT_BYTES_MAX: u64 = 16 * 1024 * 1024;
const QUESTION_TOOL_NAME: &str = "AskUserQuestion";
const INPUT_REQUESTED_MESSAGE: &str = "Claude needs your input";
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
    pub event: AgentEvent,
}

#[derive(Deserialize)]
struct HookInput {
    session_id: String,
    hook_event_name: String,
    tool_name: Option<String>,
    tool_input: Option<Value>,
    tool_use_id: Option<String>,
    is_interrupt: Option<bool>,
    notification_type: Option<String>,
    message: Option<Value>,
    error: Option<Value>,
    last_assistant_message: Option<Value>,
}

#[derive(Deserialize)]
struct StatusLineInput {
    session_id: String,
    context_window: Option<ContextWindow>,
}

#[derive(Deserialize)]
struct ContextWindow {
    used_percentage: Option<f64>,
}

/// Reads a hook's input. Returns `None` for events that report nothing.
pub fn decode_hook(input: impl Read) -> Result<Option<ClaudeHookReport>, ClaudeHookError> {
    let input: HookInput = serde_json::from_reader(input.take(HOOK_INPUT_BYTES_MAX))
        .map_err(ClaudeHookError::Unreadable)?;
    let conversation = AgentConversationId::try_new(input.session_id.clone())
        .map_err(|_| ClaudeHookError::InvalidConversation)?;
    Ok(hook_event(&input).map(|event| ClaudeHookReport {
        conversation,
        event,
    }))
}

/// Reads the status line's input. Returns `None` until Claude reports its context use.
pub fn decode_status_line(input: impl Read) -> Result<Option<ClaudeHookReport>, ClaudeHookError> {
    let input: StatusLineInput = serde_json::from_reader(input.take(HOOK_INPUT_BYTES_MAX))
        .map_err(ClaudeHookError::Unreadable)?;
    let conversation = AgentConversationId::try_new(input.session_id)
        .map_err(|_| ClaudeHookError::InvalidConversation)?;
    let context = input
        .context_window
        .and_then(|window| window.used_percentage)
        .and_then(context_use);
    Ok(context.map(|context| ClaudeHookReport {
        conversation,
        event: AgentEvent::ContextMeasured(context),
    }))
}

fn context_use(percent: f64) -> Option<AgentContextUse> {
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
    Some(match input.hook_event_name.as_str() {
        "SessionStart" => AgentEvent::SessionStarted,
        "SessionEnd" => AgentEvent::SessionEnded,
        "UserPromptSubmit" => AgentEvent::PromptSubmitted,
        "PreToolUse" => match questions() {
            Some(questions) => AgentEvent::QuestionsAsked {
                questions,
                tool_use: tool_use(),
            },
            None => AgentEvent::ToolStarted {
                step: step(input)?,
                tool_use: tool_use(),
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
            interrupted: false,
        },
        "PostToolUseFailure" => AgentEvent::ToolFinished {
            tool_use: tool_use(),
            interrupted: input.is_interrupt == Some(true),
        },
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
        "Stop" => AgentEvent::TurnStopped,
        "StopFailure" => AgentEvent::TurnFailed(AgentFailure {
            kind: text_of(input.error.as_ref()).or_else(|| AgentText::from_text("unknown"))?,
            message: text_of(input.last_assistant_message.as_ref()),
        }),
        _ => return None,
    })
}

fn text_of(value: Option<&Value>) -> Option<AgentText> {
    AgentText::from_text(value?.as_str()?)
}

fn step(input: &HookInput) -> Option<AgentStep> {
    let tool = AgentToolName::from_text(input.tool_name.as_deref()?)?;
    let summary = input.tool_input.as_ref().and_then(|tool_input| {
        STEP_SUMMARY_FIELDS
            .iter()
            .find_map(|field| text_of(tool_input.get(field)))
    });
    Some(AgentStep { tool, summary })
}

/// An `AskUserQuestion` call's questions, keeping the options a digit can choose.
fn questions(tool_input: &Value) -> Option<AgentQuestions> {
    let questions = tool_input
        .get("questions")?
        .as_array()?
        .iter()
        .take(AGENT_QUESTIONS_MAX)
        .filter_map(|question| {
            let options = question
                .get("options")?
                .as_array()?
                .iter()
                .filter_map(|option| text_of(option.get("label")))
                .take(AGENT_QUESTION_OPTIONS_MAX)
                .collect();
            AgentQuestion::try_new(
                text_of(question.get("header")),
                text_of(question.get("question"))?,
                question.get("multiSelect").and_then(Value::as_bool) == Some(true),
                options,
            )
            .ok()
        })
        .collect();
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
            Some(AgentEvent::SessionStarted)
        );
        assert_eq!(
            decode(&hook("UserPromptSubmit", r#","prompt":"go""#)),
            Some(AgentEvent::PromptSubmitted)
        );
        assert_eq!(decode(&hook("Stop", "")), Some(AgentEvent::TurnStopped));
        assert_eq!(
            decode(&hook("SessionEnd", r#","reason":"clear""#)),
            Some(AgentEvent::SessionEnded)
        );
        assert_eq!(decode(&hook("PreCompact", "")), None);
        let report = decode_hook(hook("Stop", "").as_bytes()).unwrap().unwrap();
        assert_eq!(report.conversation.as_ref(), "conv-1");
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
            })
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
            Some(AgentEvent::ContextMeasured(
                AgentContextUse::try_new(42).unwrap()
            ))
        );
        assert_eq!(status("null"), None);
        assert_eq!(status("180"), None);
    }
}
