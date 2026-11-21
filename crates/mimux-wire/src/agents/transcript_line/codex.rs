use jiff::Timestamp;
use mimux_models::agents::transcripts::{
    TranscriptEvent, TranscriptFacts, TranscriptLine, TranscriptOrdinal, TranscriptSessionId,
    TranscriptText, TranscriptTitle, TranscriptTitleSource, TranscriptTokenCount, TranscriptTokens,
};
use serde::{Deserialize, de::IgnoredAny};

use super::{
    MessageContent, RawText, TranscriptLineError, label, parse_record, timestamp, working_directory,
};

const FAILED_STATUS: &str = "failed";

/// A rollout record's type and its payload's type, read before the fields that type carries.
#[derive(Deserialize)]
struct CodexEnvelope<'a> {
    #[serde(rename = "type", borrow)]
    kind: RawText<'a>,
    #[serde(borrow)]
    timestamp: Option<RawText<'a>>,
    ordinal: Option<u64>,
    #[serde(borrow)]
    payload: Option<CodexPayloadKind<'a>>,
}

#[derive(Deserialize)]
struct CodexPayloadKind<'a> {
    #[serde(rename = "type", borrow)]
    kind: Option<RawText<'a>>,
    #[serde(borrow)]
    role: Option<RawText<'a>>,
    #[serde(borrow)]
    phase: Option<RawText<'a>>,
}

#[derive(Deserialize)]
struct CodexRecord<P> {
    payload: P,
}

#[derive(Deserialize)]
struct SessionMetaPayload<'a> {
    #[serde(borrow)]
    id: Option<RawText<'a>>,
    #[serde(borrow)]
    cwd: Option<RawText<'a>>,
    #[serde(borrow)]
    cli_version: Option<RawText<'a>>,
    #[serde(borrow)]
    git: Option<GitInfo<'a>>,
    #[serde(borrow)]
    source: Option<SessionSource<'a>>,
    #[serde(borrow)]
    parent_thread_id: Option<RawText<'a>>,
    subagent_history_start_ordinal: Option<u64>,
}

#[derive(Deserialize)]
struct GitInfo<'a> {
    #[serde(borrow)]
    branch: Option<RawText<'a>>,
}

/// What started the thread: a client name such as `cli`, or a parent thread that spawned it.
#[derive(Deserialize)]
#[serde(untagged)]
enum SessionSource<'a> {
    Spawned {
        #[serde(borrow)]
        subagent: SubagentSource<'a>,
    },
    Other(IgnoredAny),
}

#[derive(Deserialize)]
struct SubagentSource<'a> {
    #[serde(borrow)]
    thread_spawn: ThreadSpawn<'a>,
}

#[derive(Deserialize)]
struct ThreadSpawn<'a> {
    #[serde(borrow)]
    parent_thread_id: RawText<'a>,
}

#[derive(Deserialize)]
struct TurnContextPayload<'a> {
    #[serde(borrow)]
    model: Option<RawText<'a>>,
}

#[derive(Deserialize)]
struct ItemCompletedPayload<'a> {
    #[serde(borrow)]
    item: CompletedItem<'a>,
}

#[derive(Deserialize)]
struct CompletedItem<'a> {
    #[serde(rename = "type", borrow)]
    kind: Option<RawText<'a>>,
    #[serde(borrow)]
    content: Option<MessageContent<'a>>,
    #[serde(borrow)]
    status: Option<RawText<'a>>,
    exit_code: Option<i64>,
}

#[derive(Deserialize)]
struct UserMessagePayload<'a> {
    #[serde(borrow)]
    message: Option<RawText<'a>>,
}

#[derive(Deserialize)]
struct TokenCountPayload {
    info: Option<TokenCountInfo>,
}

#[derive(Deserialize)]
struct TokenCountInfo {
    total_token_usage: Option<TokenUsage>,
}

#[derive(Deserialize)]
struct TokenUsage {
    input_tokens: Option<u64>,
    cached_input_tokens: Option<u64>,
    cache_write_input_tokens: Option<u64>,
    output_tokens: Option<u64>,
}

impl TokenUsage {
    /// Codex's input includes the cached input it read, which counts as a cache read instead.
    fn tokens(&self) -> TranscriptTokens {
        let cached = self.cached_input_tokens.unwrap_or(0);
        TranscriptTokens {
            input: TranscriptTokenCount::new(self.input_tokens.unwrap_or(0).saturating_sub(cached)),
            cache_read: TranscriptTokenCount::new(cached),
            cache_write: TranscriptTokenCount::new(self.cache_write_input_tokens.unwrap_or(0)),
            output: TranscriptTokenCount::new(self.output_tokens.unwrap_or(0)),
        }
    }
}

#[derive(Deserialize)]
struct TaskCompletePayload<'a> {
    #[serde(borrow)]
    last_agent_message: Option<RawText<'a>>,
}

#[derive(Deserialize)]
struct MessagePayload<'a> {
    #[serde(borrow)]
    content: Option<MessageContent<'a>>,
}

/// Reads one line of a Codex rollout. Each record is scanned for its type first, and again for
/// the fields of the few types that carry what the digest counts.
pub fn parse_codex_line(line: &[u8]) -> Result<TranscriptLine, TranscriptLineError> {
    let envelope: CodexEnvelope<'_> = parse_record(line)?;
    let at = || timestamp(envelope.timestamp.as_ref().map(RawText::as_str));
    let payload = envelope.payload.as_ref();
    let kind = payload
        .and_then(|payload| payload.kind.as_ref())
        .map(RawText::as_str);
    let events = match (envelope.kind.as_str(), kind) {
        ("session_meta", _) => session_meta_events(line, at()?)?,
        ("turn_context", _) => turn_context_events(line)?,
        ("compacted", _) => vec![TranscriptEvent::Compaction { at: at()? }],
        ("event_msg", Some(kind)) => event_msg_events(line, kind, at)?,
        ("response_item", Some("message")) => {
            let role = payload
                .and_then(|payload| payload.role.as_ref())
                .map(RawText::as_str);
            let phase = payload
                .and_then(|payload| payload.phase.as_ref())
                .map(RawText::as_str);
            message_events(line, role, phase, at)?
        }
        ("response_item", Some("function_call" | "custom_tool_call")) => {
            vec![TranscriptEvent::ToolCall { at: at()? }]
        }
        (
            "response_item",
            Some(
                "reasoning" | "function_call_output" | "custom_tool_call_output" | "agent_message",
            ),
        ) => vec![TranscriptEvent::Activity { at: at()? }],
        _ => Vec::new(),
    };
    Ok(TranscriptLine {
        ordinal: envelope.ordinal.map(TranscriptOrdinal::new),
        events,
    })
}

fn session_meta_events(
    line: &[u8],
    at: Timestamp,
) -> Result<Vec<TranscriptEvent>, TranscriptLineError> {
    let record: CodexRecord<SessionMetaPayload<'_>> = parse_record(line)?;
    let meta = record.payload;
    let session = |text: Option<&RawText<'_>>| {
        text.and_then(|id| TranscriptSessionId::try_new(id.as_str().to_owned()).ok())
    };
    let spawned_by = match &meta.source {
        Some(SessionSource::Spawned { subagent }) => Some(&subagent.thread_spawn.parent_thread_id),
        _ => None,
    };
    let facts = TranscriptFacts {
        session_id: session(meta.id.as_ref()),
        parent_session_id: session(spawned_by.or(meta.parent_thread_id.as_ref())),
        cwd: working_directory(meta.cwd.as_ref().map(RawText::as_str)),
        git_branch: label(
            meta.git
                .as_ref()
                .and_then(|git| git.branch.as_ref())
                .map(RawText::as_str),
        ),
        harness_version: label(meta.cli_version.as_ref().map(RawText::as_str)),
        model: None,
        inherited_history_end: meta
            .subagent_history_start_ordinal
            .map(TranscriptOrdinal::new),
    };
    Ok(vec![
        TranscriptEvent::Session(facts),
        TranscriptEvent::Activity { at },
    ])
}

fn turn_context_events(line: &[u8]) -> Result<Vec<TranscriptEvent>, TranscriptLineError> {
    let record: CodexRecord<TurnContextPayload<'_>> = parse_record(line)?;
    Ok(label(record.payload.model.as_ref().map(RawText::as_str))
        .map(|model| {
            TranscriptEvent::Session(TranscriptFacts {
                model: Some(model),
                ..TranscriptFacts::default()
            })
        })
        .into_iter()
        .collect())
}

fn event_msg_events(
    line: &[u8],
    kind: &str,
    at: impl Fn() -> Result<Timestamp, TranscriptLineError>,
) -> Result<Vec<TranscriptEvent>, TranscriptLineError> {
    Ok(match kind {
        "item_completed" => {
            let record: CodexRecord<ItemCompletedPayload<'_>> = parse_record(line)?;
            completed_item_events(&record.payload.item, at()?)
        }
        "user_message" => {
            let record: CodexRecord<UserMessagePayload<'_>> = parse_record(line)?;
            let text = record.payload.message.as_ref().map_or("", RawText::as_str);
            vec![TranscriptEvent::Prompt {
                at: at()?,
                text: TranscriptText::new(text),
            }]
        }
        "token_count" => {
            let record: CodexRecord<TokenCountPayload> = parse_record(line)?;
            let usage = record.payload.info.and_then(|info| info.total_token_usage);
            match usage {
                Some(usage) => vec![TranscriptEvent::TokenUsage {
                    at: at()?,
                    message_id: None,
                    tokens: usage.tokens(),
                }],
                None => vec![TranscriptEvent::Activity { at: at()? }],
            }
        }
        "task_complete" => {
            let record: CodexRecord<TaskCompletePayload<'_>> = parse_record(line)?;
            let final_answer = record
                .payload
                .last_agent_message
                .as_ref()
                .map(|text| TranscriptText::new(text.as_str()))
                .filter(|text| !text.is_empty());
            vec![TranscriptEvent::TurnEnd {
                at: at()?,
                final_answer,
            }]
        }
        "turn_aborted" => vec![TranscriptEvent::Interrupt { at: at()? }],
        "stream_error" => vec![TranscriptEvent::ApiRetry { at: at()? }],
        "error" => vec![TranscriptEvent::ApiError { at: at()? }],
        "agent_message" | "agent_reasoning" | "patch_apply_end" | "web_search_end"
        | "exec_command_end" | "mcp_tool_call_end" => vec![TranscriptEvent::Activity { at: at()? }],
        _ => Vec::new(),
    })
}

fn completed_item_events(item: &CompletedItem<'_>, at: Timestamp) -> Vec<TranscriptEvent> {
    match item.kind.as_ref().map(RawText::as_str) {
        Some("UserMessage") => vec![TranscriptEvent::Prompt {
            at,
            text: TranscriptText::new(
                &item
                    .content
                    .as_ref()
                    .and_then(MessageContent::text)
                    .unwrap_or_default(),
            ),
        }],
        Some("CommandExecution") => {
            let failed = item.status.as_ref().map(RawText::as_str) == Some(FAILED_STATUS)
                || item.exit_code.is_some_and(|code| code != 0);
            vec![if failed {
                TranscriptEvent::ToolFailure { at }
            } else {
                TranscriptEvent::Activity { at }
            }]
        }
        // The rollout's `compacted` record counts each compaction.
        Some("ContextCompaction") => Vec::new(),
        _ => vec![TranscriptEvent::Activity { at }],
    }
}

fn message_events(
    line: &[u8],
    role: Option<&str>,
    phase: Option<&str>,
    at: impl Fn() -> Result<Timestamp, TranscriptLineError>,
) -> Result<Vec<TranscriptEvent>, TranscriptLineError> {
    if role != Some("assistant") {
        return Ok(Vec::new());
    }
    if phase != Some("final_answer") {
        return Ok(vec![TranscriptEvent::Activity { at: at()? }]);
    }
    let record: CodexRecord<MessagePayload<'_>> = parse_record(line)?;
    let text = record
        .payload
        .content
        .as_ref()
        .and_then(MessageContent::text)
        .map(|text| TranscriptText::new(&text));
    Ok(vec![TranscriptEvent::AssistantMessage {
        at: at()?,
        message_id: None,
        text,
    }])
}

/// One line of Codex's `session_index.jsonl`, which names threads; a thread's latest line
/// holds its current name.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CodexSessionIndexEntry {
    pub session_id: TranscriptSessionId,
    pub title: Option<TranscriptTitle>,
    pub updated_at: Option<Timestamp>,
}

#[derive(Deserialize)]
struct SessionIndexLine<'a> {
    #[serde(borrow)]
    id: RawText<'a>,
    #[serde(borrow)]
    thread_name: Option<RawText<'a>>,
    #[serde(borrow)]
    updated_at: Option<RawText<'a>>,
}

pub fn parse_codex_session_index_line(
    line: &[u8],
) -> Result<CodexSessionIndexEntry, TranscriptLineError> {
    let entry: SessionIndexLine<'_> = parse_record(line)?;
    let session_id = TranscriptSessionId::try_new(entry.id.as_str().to_owned())
        .map_err(|_| TranscriptLineError::SessionId)?;
    Ok(CodexSessionIndexEntry {
        session_id,
        title: label(entry.thread_name.as_ref().map(RawText::as_str)).map(|text| TranscriptTitle {
            text,
            source: TranscriptTitleSource::Custom,
        }),
        updated_at: entry
            .updated_at
            .as_ref()
            .and_then(|text| text.as_str().parse().ok()),
    })
}

#[cfg(test)]
mod tests {
    use mimux_models::agents::{
        AgentHarness,
        transcripts::{TranscriptDigest, TranscriptTokenAccounting},
    };

    use super::*;

    const AT: &str = "2026-03-01T10:00:00.000Z";

    fn at() -> Timestamp {
        AT.parse().unwrap()
    }

    fn record(ordinal: u64, kind: &str, payload: &str) -> String {
        format!(r#"{{"timestamp":"{AT}","ordinal":{ordinal},"type":"{kind}","payload":{payload}}}"#)
    }

    fn event_msg(payload: &str) -> String {
        record(5, "event_msg", payload)
    }

    fn response_item(payload: &str) -> String {
        record(5, "response_item", payload)
    }

    fn events(line: &str) -> Vec<TranscriptEvent> {
        parse_codex_line(line.as_bytes()).unwrap().events
    }

    fn session_meta(ordinal: u64, id: &str, source: &str, extra: &str) -> String {
        record(
            ordinal,
            "session_meta",
            &format!(
                r#"{{"id":"{id}","cwd":"/work/app","originator":"codex_cli_rs","cli_version":"0.9.0","source":{source},"git":{{"branch":"main","commit_hash":"abc"}},"base_instructions":{{"text":"long"}}{extra}}}"#
            ),
        )
    }

    fn facts_of(line: &str) -> TranscriptFacts {
        events(line)
            .into_iter()
            .find_map(|event| match event {
                TranscriptEvent::Session(facts) => Some(facts),
                _ => None,
            })
            .unwrap()
    }

    #[test]
    fn session_meta_names_the_thread_and_a_spawning_parent() {
        let line = session_meta(0, "thread-1", r#""cli""#, "");
        assert_eq!(
            parse_codex_line(line.as_bytes()).unwrap().ordinal,
            Some(TranscriptOrdinal::new(0))
        );
        let facts = facts_of(&line);
        assert_eq!(
            facts.session_id.as_ref().map(AsRef::as_ref),
            Some("thread-1")
        );
        assert_eq!(facts.parent_session_id, None);
        assert_eq!(facts.cwd.as_ref().map(AsRef::as_ref), Some("/work/app"));
        assert_eq!(facts.git_branch.as_ref().map(AsRef::as_ref), Some("main"));
        assert_eq!(
            facts.harness_version.as_ref().map(AsRef::as_ref),
            Some("0.9.0")
        );
        assert!(events(&line).contains(&TranscriptEvent::Activity { at: at() }));

        let spawned = facts_of(&session_meta(
            0,
            "thread-2",
            r#"{"subagent":{"thread_spawn":{"parent_thread_id":"thread-1","depth":1,"agent_role":"worker"}}}"#,
            r#","subagent_history_start_ordinal":4"#,
        ));
        assert_eq!(
            spawned.parent_session_id.as_ref().map(AsRef::as_ref),
            Some("thread-1")
        );
        assert_eq!(
            spawned.inherited_history_end,
            Some(TranscriptOrdinal::new(4))
        );
        let other_subagent = facts_of(&session_meta(0, "thread-3", r#"{"subagent":"review"}"#, ""));
        assert_eq!(other_subagent.parent_session_id, None);
    }

    #[test]
    fn turn_context_names_the_model() {
        let facts = facts_of(&record(
            1,
            "turn_context",
            r#"{"cwd":"/work","model":"gpt-test","effort":"high"}"#,
        ));
        assert_eq!(facts.model.as_ref().map(AsRef::as_ref), Some("gpt-test"));
    }

    #[test]
    fn user_messages_in_either_format_are_prompts() {
        let prompt = |text: &str| TranscriptEvent::Prompt {
            at: at(),
            text: TranscriptText::new(text),
        };
        assert_eq!(
            events(&event_msg(
                r#"{"type":"item_completed","thread_id":"t","turn_id":"u","item":{"type":"UserMessage","id":"i","content":[{"type":"text","text":"ship it"},{"type":"skill","name":"tdd","path":"/s"}]}}"#
            )),
            [prompt("ship it")]
        );
        assert_eq!(
            events(&event_msg(
                r#"{"type":"user_message","message":"legacy prompt","images":[]}"#
            )),
            [prompt("legacy prompt")]
        );
        assert_eq!(
            events(&response_item(
                r#"{"type":"message","role":"user","content":[{"type":"input_text","text":"injected context"}]}"#
            )),
            []
        );
    }

    #[test]
    fn failed_commands_count_tool_failures() {
        let command = |status: &str, exit_code: &str| {
            events(&event_msg(&format!(
                r#"{{"type":"item_completed","item":{{"type":"CommandExecution","id":"c","command":"ls","aggregated_output":"lots","status":"{status}","exit_code":{exit_code}}}}}"#
            )))
        };
        assert_eq!(
            command("failed", "1"),
            [TranscriptEvent::ToolFailure { at: at() }]
        );
        assert_eq!(
            command("completed", "2"),
            [TranscriptEvent::ToolFailure { at: at() }]
        );
        assert_eq!(
            command("completed", "0"),
            [TranscriptEvent::Activity { at: at() }]
        );
        assert_eq!(
            command("completed", "null"),
            [TranscriptEvent::Activity { at: at() }]
        );
    }

    #[test]
    fn token_counts_are_running_totals_with_cached_input_apart() {
        let line = event_msg(
            r#"{"type":"token_count","info":{"total_token_usage":{"input_tokens":1000,"cached_input_tokens":800,"cache_write_input_tokens":0,"output_tokens":50,"reasoning_output_tokens":20,"total_tokens":1050},"last_token_usage":{"input_tokens":1}},"rate_limits":{}}"#,
        );
        assert_eq!(
            events(&line),
            [TranscriptEvent::TokenUsage {
                at: at(),
                message_id: None,
                tokens: TranscriptTokens {
                    input: TranscriptTokenCount::new(200),
                    cache_read: TranscriptTokenCount::new(800),
                    cache_write: TranscriptTokenCount::new(0),
                    output: TranscriptTokenCount::new(50),
                },
            }]
        );
        assert_eq!(
            events(&event_msg(
                r#"{"type":"token_count","info":null,"rate_limits":{}}"#
            )),
            [TranscriptEvent::Activity { at: at() }]
        );
    }

    #[test]
    fn turn_completion_names_the_final_answer() {
        assert_eq!(
            events(&event_msg(
                r#"{"type":"task_complete","turn_id":"u","last_agent_message":"Shipped."}"#
            )),
            [TranscriptEvent::TurnEnd {
                at: at(),
                final_answer: Some(TranscriptText::new("Shipped."))
            }]
        );
        assert_eq!(
            events(&event_msg(
                r#"{"type":"task_complete","last_agent_message":null}"#
            )),
            [TranscriptEvent::TurnEnd {
                at: at(),
                final_answer: None
            }]
        );
        assert_eq!(
            events(&response_item(
                r#"{"type":"message","role":"assistant","phase":"final_answer","content":[{"type":"output_text","text":"Final."}]}"#
            )),
            [TranscriptEvent::AssistantMessage {
                at: at(),
                message_id: None,
                text: Some(TranscriptText::new("Final."))
            }]
        );
        assert_eq!(
            events(&response_item(
                r#"{"type":"message","role":"assistant","phase":"commentary","content":[{"type":"output_text","text":"Looking."}]}"#
            )),
            [TranscriptEvent::Activity { at: at() }]
        );
    }

    #[test]
    fn calls_interrupts_and_compactions_count_once_each() {
        for payload in [
            r#"{"type":"function_call","name":"exec","arguments":"{}","call_id":"c"}"#,
            r#"{"type":"custom_tool_call","name":"exec","input":"ls","call_id":"c"}"#,
        ] {
            assert_eq!(
                events(&response_item(payload)),
                [TranscriptEvent::ToolCall { at: at() }]
            );
        }
        assert_eq!(
            events(&response_item(
                r#"{"type":"custom_tool_call_output","call_id":"c","output":"huge"}"#
            )),
            [TranscriptEvent::Activity { at: at() }]
        );
        assert_eq!(
            events(&event_msg(
                r#"{"type":"turn_aborted","reason":"interrupted"}"#
            )),
            [TranscriptEvent::Interrupt { at: at() }]
        );
        assert_eq!(
            events(&record(
                9,
                "compacted",
                r#"{"message":"","replacement_history":[{"type":"message"}]}"#
            )),
            [TranscriptEvent::Compaction { at: at() }]
        );
        assert_eq!(events(&event_msg(r#"{"type":"context_compacted"}"#)), []);
        assert_eq!(
            events(&event_msg(
                r#"{"type":"item_completed","item":{"type":"ContextCompaction","id":"x"}}"#
            )),
            []
        );
    }

    #[test]
    fn records_before_a_prompt_and_unknown_records_are_not_activity() {
        for line in [
            event_msg(r#"{"type":"task_started","turn_id":"u"}"#),
            event_msg(r#"{"type":"thread_settings_applied"}"#),
            record(3, "world_state", "{}"),
            record(3, "token_usage_record", "{}"),
            record(3, "something_new", "{}"),
        ] {
            assert_eq!(events(&line), [], "{line}");
        }
        assert!(matches!(
            parse_codex_line(b"not json"),
            Err(TranscriptLineError::Unreadable(_))
        ));
        assert!(matches!(
            parse_codex_line(br#"{"type":"compacted","payload":{}}"#),
            Err(TranscriptLineError::Timestamp)
        ));
    }

    #[test]
    fn session_index_lines_name_threads() {
        let entry = parse_codex_session_index_line(
            br#"{"id":"thread-1","thread_name":"Fix the build","updated_at":"2026-03-01T10:00:00Z"}"#,
        )
        .unwrap();
        assert_eq!(entry.session_id.as_ref(), "thread-1");
        assert_eq!(
            entry.title.as_ref().map(|title| title.text.as_ref()),
            Some("Fix the build")
        );
        assert_eq!(
            entry.updated_at,
            Some("2026-03-01T10:00:00Z".parse().unwrap())
        );
        assert!(matches!(
            parse_codex_session_index_line(br#"{"id":"bad id","thread_name":"x"}"#),
            Err(TranscriptLineError::SessionId)
        ));
    }

    #[test]
    fn a_spawned_thread_skips_its_inherited_history() {
        let lines = [
            session_meta(
                0,
                "child",
                r#"{"subagent":{"thread_spawn":{"parent_thread_id":"parent"}}}"#,
                r#","subagent_history_start_ordinal":3"#,
            ),
            session_meta(1, "parent", r#""cli""#, ""),
            record(2, "compacted", r#"{"message":""}"#),
            record(
                3,
                "response_item",
                r#"{"type":"custom_tool_call","name":"exec","input":"ls"}"#,
            ),
            record(
                4,
                "event_msg",
                r#"{"type":"token_count","info":{"total_token_usage":{"input_tokens":10,"cached_input_tokens":4,"output_tokens":2}}}"#,
            ),
        ];
        let mut digest =
            TranscriptDigest::new(TranscriptTokenAccounting::for_harness(AgentHarness::Codex));
        for line in &lines {
            digest.apply_line(parse_codex_line(line.as_bytes()).unwrap());
        }
        assert_eq!(
            digest.facts().session_id.as_ref().map(AsRef::as_ref),
            Some("child")
        );
        assert_eq!(
            digest.facts().parent_session_id.as_ref().map(AsRef::as_ref),
            Some("parent")
        );
        assert_eq!(digest.counts().compactions, 0);
        assert_eq!(digest.counts().tool_calls, 1);
        assert_eq!(digest.tokens().input.get(), 6);
    }
}
