use mimux_models::agents::{
    AgentSubagentType, AgentToolUseId,
    transcripts::{
        TranscriptEvent, TranscriptFacts, TranscriptLabel, TranscriptLine, TranscriptMessageId,
        TranscriptSessionId, TranscriptText, TranscriptTitle, TranscriptTitleSource,
        TranscriptTokenCount, TranscriptTokens,
    },
};
use serde::Deserialize;

use super::{
    MessageContent, RawText, ToolResultOutcome, TranscriptLineError, label, parse_record,
    timestamp, working_directory,
};

/// The model Claude Code names on records it writes itself rather than receives from the API.
const SYNTHETIC_MODEL: &str = "<synthetic>";
const INTERRUPT_PREFIX: &str = "[Request interrupted by user";
/// Output of a local slash command, which Claude Code records as a user message.
const LOCAL_COMMAND_PREFIX: &str = "<local-command-";
const HUMAN_ORIGIN: &str = "human";

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ClaudeRecord<'a> {
    #[serde(rename = "type", borrow)]
    kind: RawText<'a>,
    #[serde(borrow)]
    subtype: Option<RawText<'a>>,
    #[serde(borrow)]
    timestamp: Option<RawText<'a>>,
    #[serde(borrow)]
    session_id: Option<RawText<'a>>,
    #[serde(borrow)]
    agent_id: Option<RawText<'a>>,
    is_sidechain: Option<bool>,
    #[serde(borrow)]
    cwd: Option<RawText<'a>>,
    #[serde(borrow)]
    git_branch: Option<RawText<'a>>,
    #[serde(borrow)]
    version: Option<RawText<'a>>,
    is_meta: Option<bool>,
    is_virtual: Option<bool>,
    is_compact_summary: Option<bool>,
    is_api_error_message: Option<bool>,
    #[serde(borrow)]
    origin: Option<ClaudeOrigin<'a>>,
    #[serde(borrow)]
    message: Option<ClaudeMessage<'a>>,
    #[serde(borrow)]
    custom_title: Option<RawText<'a>>,
    #[serde(borrow)]
    agent_name: Option<RawText<'a>>,
    #[serde(borrow)]
    ai_title: Option<RawText<'a>>,
}

#[derive(Deserialize)]
struct ClaudeOrigin<'a> {
    #[serde(borrow)]
    kind: Option<RawText<'a>>,
}

#[derive(Deserialize)]
struct ClaudeMessage<'a> {
    #[serde(borrow)]
    id: Option<RawText<'a>>,
    #[serde(borrow)]
    model: Option<RawText<'a>>,
    #[serde(borrow)]
    content: Option<MessageContent<'a>>,
    usage: Option<ClaudeUsage>,
}

#[derive(Deserialize)]
struct ClaudeUsage {
    input_tokens: Option<u64>,
    cache_creation_input_tokens: Option<u64>,
    cache_read_input_tokens: Option<u64>,
    output_tokens: Option<u64>,
}

impl ClaudeUsage {
    fn tokens(&self) -> TranscriptTokens {
        let count = |value: Option<u64>| TranscriptTokenCount::new(value.unwrap_or(0));
        TranscriptTokens {
            input: count(self.input_tokens),
            cache_read: count(self.cache_read_input_tokens),
            cache_write: count(self.cache_creation_input_tokens),
            output: count(self.output_tokens),
        }
    }
}

/// Reads one line of a Claude Code session transcript, a main session's or a subagent's.
pub fn parse_claude_line(line: &[u8]) -> Result<TranscriptLine, TranscriptLineError> {
    let record: ClaudeRecord<'_> = parse_record(line)?;
    let events = match record.kind.as_str() {
        "user" => with_facts(&record, user_events(&record)?),
        "assistant" => with_facts(&record, assistant_events(&record)?),
        "system" => with_facts(&record, system_events(&record)?),
        "custom-title" => title_events(record.custom_title.as_ref(), TranscriptTitleSource::Custom),
        "agent-name" => title_events(record.agent_name.as_ref(), TranscriptTitleSource::AgentName),
        "ai-title" => title_events(record.ai_title.as_ref(), TranscriptTitleSource::Generated),
        _ => Vec::new(),
    };
    Ok(TranscriptLine {
        ordinal: None,
        events,
    })
}

fn text_of<'r>(text: Option<&'r RawText<'_>>) -> Option<&'r str> {
    text.map(RawText::as_str)
}

fn with_facts(record: &ClaudeRecord<'_>, events: Vec<TranscriptEvent>) -> Vec<TranscriptEvent> {
    let session =
        |text| text_of(text).and_then(|id: &str| TranscriptSessionId::try_new(id.to_owned()).ok());
    let subagent = record
        .agent_id
        .as_ref()
        .filter(|_| record.is_sidechain == Some(true));
    let (session_id, parent_session_id) = match subagent {
        Some(agent_id) => (session(Some(agent_id)), session(record.session_id.as_ref())),
        None => (session(record.session_id.as_ref()), None),
    };
    let model = record
        .message
        .as_ref()
        .filter(|_| record.kind.as_str() == "assistant")
        .and_then(|message| text_of(message.model.as_ref()))
        .filter(|model| *model != SYNTHETIC_MODEL);
    let facts = TranscriptFacts {
        session_id,
        parent_session_id,
        cwd: working_directory(text_of(record.cwd.as_ref())),
        git_branch: label(text_of(record.git_branch.as_ref())),
        harness_version: label(text_of(record.version.as_ref())),
        model: label(model),
        inherited_history_end: None,
    };
    if facts == TranscriptFacts::default() {
        return events;
    }
    std::iter::once(TranscriptEvent::Session(facts))
        .chain(events)
        .collect()
}

fn record_time(record: &ClaudeRecord<'_>) -> Result<jiff::Timestamp, TranscriptLineError> {
    timestamp(text_of(record.timestamp.as_ref()))
}

fn user_events(record: &ClaudeRecord<'_>) -> Result<Vec<TranscriptEvent>, TranscriptLineError> {
    let Some(content) = record
        .message
        .as_ref()
        .and_then(|message| message.content.as_ref())
    else {
        return Ok(Vec::new());
    };
    if !content.tool_results.is_empty() {
        let at = record_time(record)?;
        return Ok(content
            .tool_results
            .iter()
            .flat_map(|outcome| {
                let failure = (*outcome == ToolResultOutcome::Failed)
                    .then_some(TranscriptEvent::ToolFailure { at });
                std::iter::once(TranscriptEvent::ToolCall { at }).chain(failure)
            })
            .collect());
    }
    let injected = record.is_meta == Some(true)
        || record.is_virtual == Some(true)
        || record.is_compact_summary == Some(true)
        || record
            .origin
            .as_ref()
            .and_then(|origin| text_of(origin.kind.as_ref()))
            .is_some_and(|kind| kind != HUMAN_ORIGIN);
    if injected {
        return Ok(Vec::new());
    }
    let text = content.text().unwrap_or_default();
    if text.starts_with(LOCAL_COMMAND_PREFIX) {
        return Ok(Vec::new());
    }
    let at = record_time(record)?;
    Ok(vec![if text.starts_with(INTERRUPT_PREFIX) {
        TranscriptEvent::Interrupt { at }
    } else {
        TranscriptEvent::Prompt {
            at,
            text: TranscriptText::new(&text),
        }
    }])
}

fn assistant_events(
    record: &ClaudeRecord<'_>,
) -> Result<Vec<TranscriptEvent>, TranscriptLineError> {
    let at = record_time(record)?;
    if record.is_api_error_message == Some(true) {
        return Ok(vec![TranscriptEvent::ApiError { at }]);
    }
    let Some(message) = record.message.as_ref() else {
        return Ok(vec![TranscriptEvent::Activity { at }]);
    };
    let synthetic =
        record.is_virtual == Some(true) || text_of(message.model.as_ref()) == Some(SYNTHETIC_MODEL);
    if synthetic {
        return Ok(vec![TranscriptEvent::Activity { at }]);
    }
    let message_id = text_of(message.id.as_ref())
        .and_then(|id| TranscriptMessageId::try_new(id.to_owned()).ok());
    let text = message
        .content
        .as_ref()
        .and_then(MessageContent::text)
        .map(|text| TranscriptText::new(&text));
    let usage = message
        .usage
        .as_ref()
        .map(|usage| TranscriptEvent::TokenUsage {
            at,
            message_id: message_id.clone(),
            tokens: usage.tokens(),
        });
    Ok(std::iter::once(TranscriptEvent::AssistantMessage {
        at,
        message_id,
        text,
    })
    .chain(usage)
    .collect())
}

fn system_events(record: &ClaudeRecord<'_>) -> Result<Vec<TranscriptEvent>, TranscriptLineError> {
    let event: fn(jiff::Timestamp) -> TranscriptEvent = match text_of(record.subtype.as_ref()) {
        Some("api_error") => |at| TranscriptEvent::ApiRetry { at },
        Some("compact_boundary") => |at| TranscriptEvent::Compaction { at },
        Some("turn_duration" | "stop_hook_summary") => |at| TranscriptEvent::TurnEnd {
            at,
            final_answer: None,
        },
        _ => return Ok(Vec::new()),
    };
    Ok(vec![event(record_time(record)?)])
}

fn title_events(text: Option<&RawText<'_>>, source: TranscriptTitleSource) -> Vec<TranscriptEvent> {
    label(text_of(text))
        .map(|text| TranscriptEvent::Title(TranscriptTitle { text, source }))
        .into_iter()
        .collect()
}

/// What a Claude Code subagent's `.meta.json` says about it.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ClaudeSubagentMeta {
    pub agent_type: Option<AgentSubagentType>,
    pub description: Option<TranscriptLabel>,
    /// The parent's `Agent` tool call that started the subagent.
    pub tool_use_id: Option<AgentToolUseId>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawSubagentMeta<'a> {
    #[serde(borrow)]
    agent_type: Option<RawText<'a>>,
    #[serde(borrow)]
    description: Option<RawText<'a>>,
    #[serde(borrow)]
    tool_use_id: Option<RawText<'a>>,
}

/// Reads a subagent's `.meta.json`; unreadable fields read as absent.
pub fn parse_claude_subagent_meta(json: &[u8]) -> Result<ClaudeSubagentMeta, TranscriptLineError> {
    let meta: RawSubagentMeta<'_> = parse_record(json)?;
    Ok(ClaudeSubagentMeta {
        agent_type: text_of(meta.agent_type.as_ref()).and_then(AgentSubagentType::from_text),
        description: label(text_of(meta.description.as_ref())),
        tool_use_id: text_of(meta.tool_use_id.as_ref())
            .and_then(|id| AgentToolUseId::try_new(id.to_owned()).ok()),
    })
}

#[cfg(test)]
mod tests {
    use jiff::Timestamp;
    use mimux_models::agents::{
        AgentHarness,
        transcripts::{TranscriptDigest, TranscriptTokenAccounting},
    };

    use super::*;

    const AT: &str = "2026-03-01T10:00:00.000Z";

    fn at() -> Timestamp {
        AT.parse().unwrap()
    }

    fn record(kind: &str, fields: &str) -> String {
        format!(
            r#"{{"type":"{kind}","timestamp":"{AT}","sessionId":"session-1","cwd":"/work/app","gitBranch":"main","version":"2.1.0"{fields}}}"#
        )
    }

    fn user(fields: &str) -> String {
        record("user", fields)
    }

    fn events(line: &str) -> Vec<TranscriptEvent> {
        parse_claude_line(line.as_bytes())
            .unwrap()
            .events
            .into_iter()
            .filter(|event| !matches!(event, TranscriptEvent::Session(_)))
            .collect()
    }

    fn facts(line: &str) -> TranscriptFacts {
        parse_claude_line(line.as_bytes())
            .unwrap()
            .events
            .into_iter()
            .find_map(|event| match event {
                TranscriptEvent::Session(facts) => Some(facts),
                _ => None,
            })
            .unwrap()
    }

    fn prompt(text: &str) -> TranscriptEvent {
        TranscriptEvent::Prompt {
            at: at(),
            text: TranscriptText::new(text),
        }
    }

    #[test]
    fn typed_prompts_are_prompts_whatever_their_content_shape() {
        assert_eq!(
            events(&user(
                r#","origin":{"kind":"human"},"message":{"role":"user","content":"fix the build"}"#
            )),
            [prompt("fix the build")]
        );
        assert_eq!(
            events(&user(
                r#","message":{"role":"user","content":[{"type":"text","text":"look"},{"type":"image","source":{"data":"AAAA"}},{"type":"text","text":"here"}]}"#
            )),
            [prompt("look\n\nhere")]
        );
        assert_eq!(
            events(&user(
                r#","message":{"role":"user","content":[{"type":"image","source":{}}]}"#
            )),
            [prompt("")]
        );
    }

    #[test]
    fn injected_user_records_are_not_prompts() {
        for fields in [
            r#","isMeta":true,"message":{"role":"user","content":"skill text"}"#,
            r#","isCompactSummary":true,"message":{"role":"user","content":"summary"}"#,
            r#","isVirtual":true,"message":{"role":"user","content":"virtual"}"#,
            r#","origin":{"kind":"task-notification"},"message":{"role":"user","content":"<task-notification>done</task-notification>"}"#,
            r#","message":{"role":"user","content":"<local-command-stdout>ok</local-command-stdout>"}"#,
        ] {
            assert_eq!(events(&user(fields)), [], "{fields}");
        }
    }

    #[test]
    fn tool_results_count_calls_and_failures_but_no_prompt() {
        let huge = "x".repeat(10_000);
        let line = user(&format!(
            r#","message":{{"role":"user","content":[{{"type":"tool_result","tool_use_id":"t1","content":"{huge}"}},{{"type":"tool_result","tool_use_id":"t2","is_error":true,"content":[{{"type":"text","text":"boom"}}]}}]}},"toolUseResult":{{"stdout":"{huge}"}}"#
        ));
        assert_eq!(
            events(&line),
            [
                TranscriptEvent::ToolCall { at: at() },
                TranscriptEvent::ToolCall { at: at() },
                TranscriptEvent::ToolFailure { at: at() },
            ]
        );
    }

    #[test]
    fn an_interruption_marker_counts_an_interrupt() {
        for text in [
            "[Request interrupted by user]",
            "[Request interrupted by user for tool use]",
        ] {
            let line = user(&format!(
                r#","message":{{"role":"user","content":[{{"type":"text","text":"{text}"}}]}}"#
            ));
            assert_eq!(events(&line), [TranscriptEvent::Interrupt { at: at() }]);
        }
    }

    #[test]
    fn responses_carry_their_text_usage_and_model() {
        let line = record(
            "assistant",
            r#","message":{"id":"msg_1","model":"claude-test","content":[{"type":"thinking","thinking":"hmm"},{"type":"text","text":"Done."},{"type":"tool_use","id":"t1","input":{"command":"ls"}}],"usage":{"input_tokens":3,"cache_creation_input_tokens":20,"cache_read_input_tokens":100,"output_tokens":7}}"#,
        );
        let message_id = TranscriptMessageId::try_new("msg_1".to_owned()).ok();
        let facts = facts(&line);
        assert_eq!(facts.model.as_ref().map(AsRef::as_ref), Some("claude-test"));
        assert_eq!(facts.git_branch.as_ref().map(AsRef::as_ref), Some("main"));
        assert_eq!(
            events(&line),
            [
                TranscriptEvent::AssistantMessage {
                    at: at(),
                    message_id: message_id.clone(),
                    text: Some(TranscriptText::new("Done.")),
                },
                TranscriptEvent::TokenUsage {
                    at: at(),
                    message_id,
                    tokens: TranscriptTokens {
                        input: TranscriptTokenCount::new(3),
                        cache_read: TranscriptTokenCount::new(100),
                        cache_write: TranscriptTokenCount::new(20),
                        output: TranscriptTokenCount::new(7),
                    },
                },
            ]
        );
    }

    #[test]
    fn synthetic_responses_are_activity_and_api_error_messages_count_errors() {
        for fields in [
            r#","isVirtual":true,"message":{"id":"v1","model":"<synthetic>","content":[{"type":"tool_use","id":"t"}],"usage":{"output_tokens":0}}"#,
            r#","message":{"id":"v2","model":"<synthetic>","content":[{"type":"text","text":"No response requested."}]}"#,
        ] {
            let parsed = parse_claude_line(record("assistant", fields).as_bytes())
                .unwrap()
                .events;
            assert!(
                parsed.iter().all(|event| match event {
                    TranscriptEvent::Session(facts) => facts.model.is_none(),
                    event => *event == TranscriptEvent::Activity { at: at() },
                }),
                "{fields}"
            );
        }
        let error = record(
            "assistant",
            r#","isApiErrorMessage":true,"message":{"model":"<synthetic>","content":[{"type":"text","text":"API Error"}]}"#,
        );
        assert_eq!(events(&error), [TranscriptEvent::ApiError { at: at() }]);
    }

    #[test]
    fn system_records_count_retries_compactions_and_turn_ends() {
        let system =
            |subtype: &str| events(&record("system", &format!(r#","subtype":"{subtype}""#)));
        assert_eq!(
            system("api_error"),
            [TranscriptEvent::ApiRetry { at: at() }]
        );
        assert_eq!(
            system("compact_boundary"),
            [TranscriptEvent::Compaction { at: at() }]
        );
        assert_eq!(
            system("turn_duration"),
            [TranscriptEvent::TurnEnd {
                at: at(),
                final_answer: None
            }]
        );
        assert_eq!(system("away_summary"), []);
    }

    #[test]
    fn title_records_name_their_source() {
        let title = |line: &str| match parse_claude_line(line.as_bytes())
            .unwrap()
            .events
            .as_slice()
        {
            [TranscriptEvent::Title(title)] => Some((title.text.to_string(), title.source)),
            _ => None,
        };
        assert_eq!(
            title(r#"{"type":"custom-title","customTitle":"Mine","sessionId":"s"}"#),
            Some(("Mine".to_owned(), TranscriptTitleSource::Custom))
        );
        assert_eq!(
            title(r#"{"type":"agent-name","agentName":"Helper","sessionId":"s"}"#),
            Some(("Helper".to_owned(), TranscriptTitleSource::AgentName))
        );
        assert_eq!(
            title(r#"{"type":"ai-title","aiTitle":"Summary","sessionId":"s"}"#),
            Some(("Summary".to_owned(), TranscriptTitleSource::Generated))
        );
    }

    #[test]
    fn subagent_records_name_the_subagent_and_its_parent() {
        let line = user(
            r#","isSidechain":true,"agentId":"a1b2","message":{"role":"user","content":"task"}"#,
        );
        let facts = facts(&line);
        assert_eq!(facts.session_id.as_ref().map(AsRef::as_ref), Some("a1b2"));
        assert_eq!(
            facts.parent_session_id.as_ref().map(AsRef::as_ref),
            Some("session-1")
        );
        assert_eq!(facts.cwd.as_ref().map(AsRef::as_ref), Some("/work/app"));
    }

    #[test]
    fn unknown_records_are_ignored_and_malformed_ones_refused() {
        assert_eq!(
            events(r#"{"type":"queue-operation","operation":"enqueue"}"#),
            []
        );
        assert!(matches!(
            parse_claude_line(b"{\"type\":\"user\""),
            Err(TranscriptLineError::Unreadable(_))
        ));
        assert!(matches!(
            parse_claude_line(br#"{"type":"user","message":{"content":"hi"}}"#),
            Err(TranscriptLineError::Timestamp)
        ));
    }

    #[test]
    fn subagent_meta_names_its_type_description_and_tool_call() {
        let meta = parse_claude_subagent_meta(
            br#"{"agentType":"Explore","description":"Find the parser","toolUseId":"toolu_1","model":"x","spawnDepth":1}"#,
        )
        .unwrap();
        assert_eq!(meta.agent_type.as_ref().map(AsRef::as_ref), Some("Explore"));
        assert_eq!(
            meta.description.as_ref().map(AsRef::as_ref),
            Some("Find the parser")
        );
        assert_eq!(
            meta.tool_use_id.as_ref().map(AsRef::as_ref),
            Some("toolu_1")
        );
        assert_eq!(
            parse_claude_subagent_meta(b"{}").unwrap(),
            ClaudeSubagentMeta::default()
        );
    }

    #[test]
    fn a_session_digests_each_response_once() {
        let assistant = |id: &str, block: &str, output: u64| {
            record(
                "assistant",
                &format!(
                    r#","message":{{"id":"{id}","model":"claude-test","content":[{block}],"usage":{{"input_tokens":1,"output_tokens":{output}}}}}"#
                ),
            )
        };
        let lines = [
            user(r#","message":{"role":"user","content":"go"}"#),
            assistant("m1", r#"{"type":"tool_use","id":"t1","input":{}}"#, 2),
            user(
                r#","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"t1","content":"ok"}]}"#,
            ),
            assistant("m2", r#"{"type":"text","text":"All done."}"#, 5),
            assistant("m2", r#"{"type":"tool_use","id":"t2","input":{}}"#, 9),
        ];
        let mut digest = TranscriptDigest::new(TranscriptTokenAccounting::for_harness(
            AgentHarness::ClaudeCode,
        ));
        for line in &lines {
            digest.apply_line(parse_claude_line(line.as_bytes()).unwrap());
        }
        assert_eq!(digest.tokens().input.get(), 2);
        assert_eq!(digest.tokens().output.get(), 11);
        assert_eq!(digest.counts().tool_calls, 1);
        let turn = digest.open_turn().unwrap();
        assert_eq!(turn.answer.as_ref().map(AsRef::as_ref), Some("All done."));
        assert_eq!(
            digest.facts().session_id.as_ref().map(AsRef::as_ref),
            Some("session-1")
        );
    }
}
