//! Reads the JSON that Codex hands its hooks on standard input, and what its session transcript
//! and session index say about the conversation's context use and title.

use std::io::Read;

use mimux_models::agents::{
    AgentContextTokens, AgentConversationId, AgentEvent, AgentStatusLine, AgentStep,
    AgentSubagentId, AgentText, AgentToolName, AgentToolUseId, AgentWorkingDirectory,
};
use serde::Deserialize;
use serde_json::Value;

use super::claude_hook::{
    ClaudeHookError, HOOK_INPUT_BYTES_MAX, calling_subagent, context_use, session_end_reason,
    session_start_source, step_summary, text_of, turn_message, working_directory,
};

const PATCH_TOOL_NAME: &str = "apply_patch";
/// The headers that open each file's section of an `apply_patch` call's patch.
const PATCH_FILE_HEADERS: [&str; 3] = ["*** Update File: ", "*** Add File: ", "*** Delete File: "];
/// Tokens Codex counts as always in the context, which its own context meter leaves out.
const CONTEXT_BASELINE_TOKENS: u64 = 12_000;

/// What one Codex hook run reports about its conversation.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CodexHookReport {
    pub conversation: AgentConversationId,
    /// `None` for hooks that change nothing the agent shows, such as a subagent's prompt.
    pub event: Option<AgentEvent>,
    /// The session transcript, where Codex records its context use.
    pub transcript_path: Option<String>,
    /// The conversation's working directory, which its client's matches.
    pub working_directory: Option<AgentWorkingDirectory>,
}

#[derive(Deserialize)]
struct HookInput {
    session_id: String,
    hook_event_name: String,
    transcript_path: Option<String>,
    cwd: Option<String>,
    /// `SessionStart`'s `startup`, `resume`, or `clear`.
    source: Option<String>,
    /// `SessionEnd`'s reason, such as `clear`.
    reason: Option<String>,
    tool_name: Option<String>,
    tool_input: Option<Value>,
    tool_use_id: Option<String>,
    /// A `PreToolUse` for a call Codex only reviews: nothing runs and no `PostToolUse` follows.
    #[serde(default)]
    review_only: bool,
    /// Present only for a subagent's hooks.
    agent_id: Option<String>,
    /// The subagent's kind, such as `worker`, with `agent_id`.
    agent_type: Option<String>,
    last_assistant_message: Option<Value>,
}

/// Reads a hook's input.
pub fn decode_hook(input: impl Read) -> Result<CodexHookReport, ClaudeHookError> {
    let input: HookInput = serde_json::from_reader(input.take(HOOK_INPUT_BYTES_MAX))
        .map_err(ClaudeHookError::Unreadable)?;
    let conversation = AgentConversationId::try_new(input.session_id.clone())
        .map_err(|_| ClaudeHookError::InvalidConversation)?;
    Ok(CodexHookReport {
        conversation,
        event: hook_event(&input),
        transcript_path: input.transcript_path.filter(|path| !path.is_empty()),
        working_directory: working_directory(input.cwd),
    })
}

fn hook_event(input: &HookInput) -> Option<AgentEvent> {
    let tool_use = || {
        input
            .tool_use_id
            .clone()
            .and_then(|id| AgentToolUseId::try_new(id).ok())
    };
    let by_subagent = input.agent_id.is_some();
    let calling = || calling_subagent(input.agent_id.as_deref(), input.agent_type.as_deref()).ok();
    let subagent = || {
        input
            .agent_id
            .clone()
            .and_then(|id| AgentSubagentId::try_new(id).ok())
    };
    Some(match input.hook_event_name.as_str() {
        "SessionStart" => AgentEvent::SessionStarted(session_start_source(input.source.as_deref())),
        "SessionEnd" => AgentEvent::SessionEnded(session_end_reason(input.reason.as_deref())),
        // A subagent's own prompt starts no turn of its parent.
        "UserPromptSubmit" if !by_subagent => AgentEvent::PromptSubmitted,
        "PreToolUse" if !input.review_only => AgentEvent::ToolStarted {
            step: step(input)?,
            tool_use: tool_use(),
            subagent: calling()?,
        },
        "PermissionRequest" if !by_subagent => AgentEvent::PermissionRequested(step(input)?),
        "PostToolUse" => AgentEvent::ToolFinished {
            tool_use: tool_use(),
            interrupted: false,
            subagent: calling()?,
        },
        "SubagentStart" => AgentEvent::SubagentStarted(calling()??),
        "SubagentStop" => AgentEvent::SubagentStopped(subagent()?),
        "Stop" if !by_subagent => AgentEvent::TurnStopped {
            background_subagents: None,
            message: turn_message(input.last_assistant_message.as_ref()),
        },
        // The owner interrupted the turn, which ends it as aborted.
        "Interrupt" if !by_subagent => AgentEvent::Idle,
        _ => return None,
    })
}

fn step(input: &HookInput) -> Option<AgentStep> {
    let tool_name = input.tool_name.as_deref()?;
    let tool = AgentToolName::from_text(tool_name)?;
    let summary = input.tool_input.as_ref().and_then(|tool_input| {
        if tool_name == PATCH_TOOL_NAME {
            patched_file(tool_input)
        } else {
            step_summary(tool_input)
        }
    });
    Some(AgentStep { tool, summary })
}

/// The first file an `apply_patch` call changes, rather than its whole patch.
fn patched_file(tool_input: &Value) -> Option<AgentText> {
    tool_input
        .get("command")?
        .as_str()?
        .lines()
        .find_map(|line| {
            PATCH_FILE_HEADERS
                .iter()
                .find_map(|header| line.strip_prefix(header))
        })
        .and_then(AgentText::from_text)
}

#[derive(Deserialize)]
struct TranscriptLine {
    #[serde(rename = "type")]
    kind: String,
    payload: Option<TranscriptPayload>,
}

#[derive(Deserialize)]
struct TranscriptPayload {
    #[serde(rename = "type")]
    kind: Option<String>,
    info: Option<TokenCountInfo>,
}

#[derive(Deserialize)]
struct TokenCountInfo {
    last_token_usage: Option<TokenUsage>,
    model_context_window: Option<u64>,
}

#[derive(Deserialize)]
struct TokenUsage {
    total_tokens: u64,
}

/// The context use the newest token count in `tail`, the end of a session transcript, records:
/// its share as Codex's own meter computes it, and its tokens. A first line cut short by the
/// tail's start is skipped.
#[must_use]
pub fn transcript_context(tail: &[u8]) -> AgentStatusLine {
    let measured = tail
        .split(|byte| *byte == b'\n')
        .rev()
        .filter_map(|line| serde_json::from_slice::<TranscriptLine>(line).ok())
        .filter(|line| line.kind == "event_msg")
        .filter_map(|line| line.payload)
        .filter(|payload| payload.kind.as_deref() == Some("token_count"))
        .find_map(|payload| payload.info);
    let Some(TokenCountInfo {
        last_token_usage: Some(usage),
        model_context_window,
    }) = measured
    else {
        return AgentStatusLine::default();
    };
    AgentStatusLine {
        context: model_context_window
            .and_then(|window| context_used_percent(usage.total_tokens, window))
            .and_then(context_use),
        context_tokens: Some(AgentContextTokens::new(usage.total_tokens)),
        ..AgentStatusLine::default()
    }
}

/// The share of the window past the baseline that the context fills, as Codex's own meter
/// computes what is left.
#[expect(
    clippy::cast_precision_loss,
    reason = "token counts stay far below the mantissa's range"
)]
fn context_used_percent(tokens: u64, window: u64) -> Option<f64> {
    let window_effective = window.checked_sub(CONTEXT_BASELINE_TOKENS)?;
    if window_effective == 0 {
        return None;
    }
    let used = tokens
        .saturating_sub(CONTEXT_BASELINE_TOKENS)
        .min(window_effective);
    Some(used as f64 / window_effective as f64 * 100.0)
}

#[derive(Deserialize)]
struct SessionIndexLine {
    id: String,
    thread_name: Option<String>,
}

/// The conversation's newest title in `tail`, the end of Codex's `session_index.jsonl`.
#[must_use]
pub fn session_index_title(tail: &[u8], conversation: &AgentConversationId) -> Option<AgentText> {
    tail.split(|byte| *byte == b'\n')
        .rev()
        .filter_map(|line| serde_json::from_slice::<SessionIndexLine>(line).ok())
        .find(|line| line.id == conversation.as_ref())
        .and_then(|line| text_of(line.thread_name.map(Value::String).as_ref()))
}

#[cfg(test)]
mod tests {
    use mimux_models::agents::{
        AgentContextUse, AgentSessionEndReason, AgentSessionStartSource, AgentSubagent,
        AgentSubagentType,
    };

    use super::*;

    fn decode(json: &str) -> Option<AgentEvent> {
        decode_hook(json.as_bytes()).unwrap().event
    }

    fn hook(event: &str, fields: &str) -> String {
        format!(
            r#"{{"session_id":"thread-1","cwd":"/work","model":"gpt-5.5","permission_mode":"bypassPermissions","transcript_path":"/home/ana/.codex/sessions/rollout.jsonl","hook_event_name":"{event}"{fields}}}"#
        )
    }

    fn step(tool: &str, summary: Option<&str>) -> AgentStep {
        AgentStep {
            tool: AgentToolName::from_text(tool).unwrap(),
            summary: summary.and_then(AgentText::from_text),
        }
    }

    #[test]
    fn lifecycle_events_map_to_reports_and_name_the_transcript_and_directory() {
        let report = decode_hook(hook("SessionStart", r#","source":"resume""#).as_bytes()).unwrap();
        assert_eq!(report.conversation.as_ref(), "thread-1");
        assert_eq!(
            report.event,
            Some(AgentEvent::SessionStarted(AgentSessionStartSource::Other))
        );
        assert_eq!(
            report.transcript_path.as_deref(),
            Some("/home/ana/.codex/sessions/rollout.jsonl")
        );
        assert_eq!(
            report.working_directory.as_ref().map(AsRef::as_ref),
            Some("/work")
        );
        assert_eq!(
            decode(&hook(
                "UserPromptSubmit",
                r#","turn_id":"t1","prompt":"go""#
            )),
            Some(AgentEvent::PromptSubmitted)
        );
        assert_eq!(
            decode(&hook(
                "Stop",
                r#","turn_id":"t1","stop_hook_active":false,"last_assistant_message":"Done""#
            )),
            Some(AgentEvent::TurnStopped {
                background_subagents: None,
                message: mimux_models::agents::AgentTurnMessage::from_text("Done"),
            })
        );
        assert_eq!(
            decode(&hook("Interrupt", r#","turn_id":"t1""#)),
            Some(AgentEvent::Idle)
        );
        assert_eq!(
            decode(&hook("SessionEnd", r#","reason":"other""#)),
            Some(AgentEvent::SessionEnded(AgentSessionEndReason::Other))
        );
        assert_eq!(
            decode(&hook("SessionEnd", r#","reason":"clear""#)),
            Some(AgentEvent::SessionEnded(AgentSessionEndReason::Clear))
        );
        assert_eq!(decode(&hook("PreCompact", "")), None);
    }

    #[test]
    fn tool_calls_carry_their_command_or_patched_file() {
        assert_eq!(
            decode(&hook(
                "PreToolUse",
                r#","tool_name":"Bash","tool_input":{"command":"just test"},"tool_use_id":"call_1""#
            )),
            Some(AgentEvent::ToolStarted {
                step: step("Bash", Some("just test")),
                tool_use: AgentToolUseId::try_new("call_1".to_owned()).ok(),
                subagent: None,
            })
        );
        assert_eq!(
            decode(&hook(
                "PreToolUse",
                r#","tool_name":"apply_patch","tool_input":{"command":"*** Begin Patch\n*** Update File: src/lib.rs\n@@\n-a\n+b\n*** End Patch"},"tool_use_id":"call_2""#
            )),
            Some(AgentEvent::ToolStarted {
                step: step("apply_patch", Some("src/lib.rs")),
                tool_use: AgentToolUseId::try_new("call_2".to_owned()).ok(),
                subagent: None,
            })
        );
        assert_eq!(
            decode(&hook(
                "PermissionRequest",
                r#","tool_name":"Bash","tool_input":{"command":"rm -rf target"}"#
            )),
            Some(AgentEvent::PermissionRequested(step(
                "Bash",
                Some("rm -rf target")
            )))
        );
        assert_eq!(
            decode(&hook(
                "PreToolUse",
                r#","tool_name":"Bash","tool_input":{"command":"rm -rf target"},"tool_use_id":"call_3","review_only":true"#
            )),
            None
        );
        assert_eq!(
            decode(&hook(
                "PostToolUse",
                r#","tool_name":"Bash","tool_input":{"command":"ls"},"tool_response":"ok","tool_use_id":"call_1""#
            )),
            Some(AgentEvent::ToolFinished {
                tool_use: AgentToolUseId::try_new("call_1".to_owned()).ok(),
                interrupted: false,
                subagent: None,
            })
        );
    }

    #[test]
    fn subagents_count_without_starting_or_ending_their_parents_turn() {
        let worker = |agent_type: Option<&str>| AgentSubagent {
            id: AgentSubagentId::try_new("agent-7".to_owned()).unwrap(),
            agent_type: agent_type.and_then(AgentSubagentType::from_text),
        };
        assert_eq!(
            decode(&hook(
                "SubagentStart",
                r#","agent_id":"agent-7","agent_type":"worker""#
            )),
            Some(AgentEvent::SubagentStarted(worker(Some("worker"))))
        );
        assert_eq!(
            decode(&hook(
                "UserPromptSubmit",
                r#","agent_id":"agent-7","prompt":"look""#
            )),
            None
        );
        assert_eq!(
            decode(&hook(
                "PreToolUse",
                r#","agent_id":"agent-7","agent_type":"worker","tool_name":"Bash","tool_input":{"command":"ls"}"#
            )),
            Some(AgentEvent::ToolStarted {
                step: step("Bash", Some("ls")),
                tool_use: None,
                subagent: Some(worker(Some("worker"))),
            })
        );
        assert_eq!(
            decode(&hook(
                "PostToolUse",
                r#","agent_id":"agent-7","tool_name":"Bash","tool_use_id":"call_3""#
            )),
            Some(AgentEvent::ToolFinished {
                tool_use: AgentToolUseId::try_new("call_3".to_owned()).ok(),
                interrupted: false,
                subagent: Some(worker(None)),
            })
        );
        assert_eq!(
            decode(&hook(
                "SubagentStop",
                r#","agent_id":"agent-7","agent_type":"worker","last_assistant_message":"done""#
            )),
            AgentSubagentId::try_new("agent-7".to_owned())
                .ok()
                .map(AgentEvent::SubagentStopped)
        );
    }

    #[test]
    fn unreadable_input_and_conversations_fail() {
        assert!(decode_hook("not json".as_bytes()).is_err());
        assert!(decode_hook(r#"{"session_id":"","hook_event_name":"Stop"}"#.as_bytes()).is_err());
    }

    #[test]
    fn the_newest_token_count_measures_the_context_past_the_baseline() {
        let tail = concat!(
            "partial line cut by the tail\n",
            r#"{"type":"event_msg","payload":{"type":"token_count","info":{"last_token_usage":{"total_tokens":20000},"model_context_window":258400}}}"#,
            "\n",
            r#"{"type":"response_item","payload":{"type":"message"}}"#,
            "\n",
            r#"{"type":"event_msg","payload":{"type":"token_count","info":{"last_token_usage":{"input_tokens":134000,"total_tokens":135200},"model_context_window":258400}}}"#,
            "\n",
            r#"{"type":"event_msg","payload":{"type":"token_count","info":null}}"#,
            "\n",
        );

        let measured = transcript_context(tail.as_bytes());

        assert_eq!(measured.context, AgentContextUse::try_new(50).ok());
        assert_eq!(
            measured.context_tokens,
            Some(AgentContextTokens::new(135_200))
        );
        assert_eq!(transcript_context(b"{}\n"), AgentStatusLine::default());
    }

    #[test]
    fn the_session_index_names_the_conversation_by_its_newest_title() {
        let conversation = AgentConversationId::try_new("thread-1".to_owned()).unwrap();
        let tail = concat!(
            r#"{"id":"thread-1","thread_name":"First name","updated_at":"2026-10-30T02:45:01Z"}"#,
            "\n",
            r#"{"id":"thread-2","thread_name":"Other","updated_at":"2026-10-30T02:46:01Z"}"#,
            "\n",
            r#"{"id":"thread-1","thread_name":"Renamed","updated_at":"2026-10-30T02:47:01Z"}"#,
            "\n",
        );

        assert_eq!(
            session_index_title(tail.as_bytes(), &conversation),
            AgentText::from_text("Renamed")
        );
        assert_eq!(
            session_index_title(
                b"",
                &AgentConversationId::try_new("thread-9".to_owned()).unwrap()
            ),
            None
        );
    }
}
