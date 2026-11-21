//! Reads Claude Code and Codex session transcripts, one JSON line at a time, into
//! harness-neutral transcript events. Fields the digest does not count, such as tool output, are
//! skipped while scanning rather than copied.

mod claude;
mod codex;

use std::{borrow::Cow, fmt};

pub use claude::{ClaudeSubagentMeta, parse_claude_line, parse_claude_subagent_meta};
pub use codex::{CodexSessionIndexEntry, parse_codex_line, parse_codex_session_index_line};
use jiff::Timestamp;
use mimux_models::agents::{AgentWorkingDirectory, transcripts::TranscriptLabel};
use serde::{
    Deserialize, Deserializer,
    de::{IgnoredAny, MapAccess, SeqAccess, Visitor},
};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum TranscriptLineError {
    #[error("transcript line is not a JSON record")]
    Unreadable(#[source] serde_json::Error),
    #[error("transcript record has no readable timestamp")]
    Timestamp,
    #[error("transcript record names an unreadable session ID")]
    SessionId,
}

fn parse_record<'a, T: Deserialize<'a>>(line: &'a [u8]) -> Result<T, TranscriptLineError> {
    serde_json::from_slice(line).map_err(TranscriptLineError::Unreadable)
}

fn timestamp(text: Option<&str>) -> Result<Timestamp, TranscriptLineError> {
    text.and_then(|text| text.parse().ok())
        .ok_or(TranscriptLineError::Timestamp)
}

fn label(text: Option<&str>) -> Option<TranscriptLabel> {
    text.and_then(TranscriptLabel::from_text)
}

fn working_directory(text: Option<&str>) -> Option<AgentWorkingDirectory> {
    text.and_then(|text| AgentWorkingDirectory::try_new(text.to_owned()).ok())
}

/// A JSON string, borrowed from the line unless it has escapes.
#[derive(Debug)]
struct RawText<'a>(Cow<'a, str>);

impl RawText<'_> {
    fn as_str(&self) -> &str {
        &self.0
    }
}

impl<'de: 'a, 'a> Deserialize<'de> for RawText<'a> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_str(RawTextVisitor)
    }
}

struct RawTextVisitor;

impl<'de> Visitor<'de> for RawTextVisitor {
    type Value = RawText<'de>;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a string")
    }

    fn visit_borrowed_str<E>(self, text: &'de str) -> Result<Self::Value, E> {
        Ok(RawText(Cow::Borrowed(text)))
    }

    fn visit_str<E>(self, text: &str) -> Result<Self::Value, E> {
        Ok(RawText(Cow::Owned(text.to_owned())))
    }
}

/// Content block types whose `text` a person or model wrote.
const TEXT_BLOCK_TYPES: [&str; 3] = ["text", "input_text", "output_text"];
const TOOL_RESULT_BLOCK_TYPE: &str = "tool_result";

/// A message's content, either a plain string or an array of typed blocks, reduced to its text
/// and its tool results. Anything else, including each block's other fields, is skipped.
#[derive(Debug, Default)]
struct MessageContent<'a> {
    texts: Vec<RawText<'a>>,
    tool_results: Vec<ToolResultOutcome>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ToolResultOutcome {
    Succeeded,
    Failed,
}

impl MessageContent<'_> {
    fn text(&self) -> Option<String> {
        let texts: Vec<&str> = self
            .texts
            .iter()
            .map(|text| text.as_str().trim())
            .filter(|text| !text.is_empty())
            .collect();
        (!texts.is_empty()).then(|| texts.join("\n\n"))
    }
}

impl<'de: 'a, 'a> Deserialize<'de> for MessageContent<'a> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(MessageContentVisitor)
    }
}

struct MessageContentVisitor;

impl<'de> Visitor<'de> for MessageContentVisitor {
    type Value = MessageContent<'de>;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("message content")
    }

    fn visit_borrowed_str<E>(self, text: &'de str) -> Result<Self::Value, E> {
        Ok(MessageContent {
            texts: vec![RawText(Cow::Borrowed(text))],
            tool_results: Vec::new(),
        })
    }

    fn visit_str<E>(self, text: &str) -> Result<Self::Value, E> {
        Ok(MessageContent {
            texts: vec![RawText(Cow::Owned(text.to_owned()))],
            tool_results: Vec::new(),
        })
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut blocks: A) -> Result<Self::Value, A::Error> {
        let mut content = MessageContent::default();
        while let Some(block) = blocks.next_element::<ContentBlock<'de>>()? {
            match block.kind.as_ref().map(RawText::as_str) {
                Some(TOOL_RESULT_BLOCK_TYPE) => content.tool_results.push(if block.is_error {
                    ToolResultOutcome::Failed
                } else {
                    ToolResultOutcome::Succeeded
                }),
                Some(kind) if TEXT_BLOCK_TYPES.contains(&kind) => {
                    content.texts.extend(block.text);
                }
                _ => {}
            }
        }
        Ok(content)
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
        while map.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
        Ok(MessageContent::default())
    }

    fn visit_unit<E>(self) -> Result<Self::Value, E> {
        Ok(MessageContent::default())
    }

    fn visit_none<E>(self) -> Result<Self::Value, E> {
        Ok(MessageContent::default())
    }

    fn visit_bool<E>(self, _: bool) -> Result<Self::Value, E> {
        Ok(MessageContent::default())
    }

    fn visit_i64<E>(self, _: i64) -> Result<Self::Value, E> {
        Ok(MessageContent::default())
    }

    fn visit_u64<E>(self, _: u64) -> Result<Self::Value, E> {
        Ok(MessageContent::default())
    }

    fn visit_f64<E>(self, _: f64) -> Result<Self::Value, E> {
        Ok(MessageContent::default())
    }
}

/// One content block's type, text, and error flag; a block that is not an object reads as
/// untyped.
#[derive(Default)]
struct ContentBlock<'a> {
    kind: Option<RawText<'a>>,
    text: Option<RawText<'a>>,
    is_error: bool,
}

impl<'de: 'a, 'a> Deserialize<'de> for ContentBlock<'a> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(ContentBlockVisitor)
    }
}

struct ContentBlockVisitor;

impl<'de> Visitor<'de> for ContentBlockVisitor {
    type Value = ContentBlock<'de>;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a content block")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
        let mut block = ContentBlock::default();
        while let Some(key) = map.next_key::<RawText<'de>>()? {
            match key.as_str() {
                "type" => block.kind = map.next_value()?,
                "text" => block.text = map.next_value()?,
                "is_error" => block.is_error = map.next_value::<Option<bool>>()?.unwrap_or(false),
                _ => {
                    map.next_value::<IgnoredAny>()?;
                }
            }
        }
        Ok(block)
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut items: A) -> Result<Self::Value, A::Error> {
        while items.next_element::<IgnoredAny>()?.is_some() {}
        Ok(ContentBlock::default())
    }

    fn visit_borrowed_str<E>(self, _: &'de str) -> Result<Self::Value, E> {
        Ok(ContentBlock::default())
    }

    fn visit_str<E>(self, _: &str) -> Result<Self::Value, E> {
        Ok(ContentBlock::default())
    }

    fn visit_unit<E>(self) -> Result<Self::Value, E> {
        Ok(ContentBlock::default())
    }

    fn visit_bool<E>(self, _: bool) -> Result<Self::Value, E> {
        Ok(ContentBlock::default())
    }

    fn visit_i64<E>(self, _: i64) -> Result<Self::Value, E> {
        Ok(ContentBlock::default())
    }

    fn visit_u64<E>(self, _: u64) -> Result<Self::Value, E> {
        Ok(ContentBlock::default())
    }

    fn visit_f64<E>(self, _: f64) -> Result<Self::Value, E> {
        Ok(ContentBlock::default())
    }
}
