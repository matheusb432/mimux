//! The transcript index's answers on the wire: session rows, search hits, one session's turns and
//! subagents, and the backlog each answer carries.

use std::time::Duration;

use jiff::Timestamp;
use mimux_models::{
    ProjectId, ProjectName,
    agents::{
        AgentHarness, AgentSubagentType, AgentWorkingDirectory,
        transcripts::{
            TranscriptAccount, TranscriptBacklog, TranscriptCounts, TranscriptFilterRequest,
            TranscriptIndexed, TranscriptLabel, TranscriptPageToken, TranscriptProject,
            TranscriptSearchHit, TranscriptSearchPage, TranscriptSessionDetail,
            TranscriptSessionId, TranscriptSessionRow, TranscriptSessionsPage,
            TranscriptSubagentRow, TranscriptSubagentTotals, TranscriptText, TranscriptTextScope,
            TranscriptTokenCount, TranscriptTokens, TranscriptTurn, TranscriptTurnIndex,
        },
    },
    claude_usage::ClaudeAccountName,
};
use prost::Message as _;

use super::{
    DecodeModelError,
    agents::{decode_harness, encode_harness},
};
use crate::pb;

/// Bounds the turns one response carries, below the 4 MiB message size gRPC clients accept by
/// default, with room for the session and its subagents.
const AGENT_TRANSCRIPT_TURNS_BYTES_MAX: usize = 3 * 1024 * 1024;
/// What a repeated field adds to each element beyond its encoding: its tag and length.
const REPEATED_ELEMENT_OVERHEAD_BYTES: usize = 8;

/// The filter a request names; an unspecified harness reads as any.
pub fn decode_transcript_filter(
    filter: Option<pb::AgentTranscriptFilter>,
) -> Result<TranscriptFilterRequest, DecodeModelError> {
    let filter = filter.unwrap_or_default();
    Ok(TranscriptFilterRequest {
        project: filter.project.filter(|project| !project.is_empty()),
        account: filter
            .account
            .filter(|account| !account.is_empty())
            .map(ClaudeAccountName::try_new)
            .transpose()
            .map_err(|_| DecodeModelError::InvalidField("filter.account"))?,
        harness: match filter.harness.map(pb::AgentHarness::try_from) {
            None | Some(Ok(pb::AgentHarness::Unspecified)) => None,
            Some(Ok(pb::AgentHarness::ClaudeCode)) => Some(AgentHarness::ClaudeCode),
            Some(Ok(pb::AgentHarness::Codex)) => Some(AgentHarness::Codex),
            Some(Err(_)) => return Err(DecodeModelError::UnknownEnum("filter.harness")),
        },
        since: filter.since.filter(|since| !since.is_empty()),
        until: filter.until.filter(|until| !until.is_empty()),
    })
}

impl From<&TranscriptFilterRequest> for pb::AgentTranscriptFilter {
    fn from(filter: &TranscriptFilterRequest) -> Self {
        Self {
            project: filter.project.clone(),
            account: filter.account.as_ref().map(ToString::to_string),
            harness: filter.harness.map(encode_harness),
            since: filter.since.clone(),
            until: filter.until.clone(),
        }
    }
}

#[must_use]
pub fn decode_transcript_text_scope(scope: i32) -> TranscriptTextScope {
    match pb::AgentTranscriptTextScope::try_from(scope) {
        Ok(pb::AgentTranscriptTextScope::Prompts) => TranscriptTextScope::Prompts,
        Ok(pb::AgentTranscriptTextScope::Answers) => TranscriptTextScope::Answers,
        Ok(
            pb::AgentTranscriptTextScope::PromptsAndAnswers
            | pb::AgentTranscriptTextScope::Unspecified,
        )
        | Err(_) => TranscriptTextScope::PromptsAndAnswers,
    }
}

#[must_use]
pub fn encode_transcript_text_scope(scope: TranscriptTextScope) -> i32 {
    match scope {
        TranscriptTextScope::Prompts => pb::AgentTranscriptTextScope::Prompts,
        TranscriptTextScope::Answers => pb::AgentTranscriptTextScope::Answers,
        TranscriptTextScope::PromptsAndAnswers => pb::AgentTranscriptTextScope::PromptsAndAnswers,
    }
    .into()
}

/// A page token a request names; an empty one asks for the first page.
pub fn decode_transcript_page_token(
    token: Option<String>,
) -> Result<Option<TranscriptPageToken>, DecodeModelError> {
    token
        .filter(|token| !token.is_empty())
        .map(TranscriptPageToken::try_new)
        .transpose()
        .map_err(|_| DecodeModelError::InvalidField("page_token"))
}

fn encode_page_token(token: Option<&TranscriptPageToken>) -> String {
    token.map_or_default(ToString::to_string)
}

fn micros(duration: Duration) -> u64 {
    u64::try_from(duration.as_micros()).unwrap_or(u64::MAX)
}

fn timestamp(micros: i64, field: &'static str) -> Result<Timestamp, DecodeModelError> {
    Timestamp::from_microsecond(micros).map_err(|_| DecodeModelError::InvalidField(field))
}

fn optional_timestamp(
    micros: Option<i64>,
    field: &'static str,
) -> Result<Option<Timestamp>, DecodeModelError> {
    micros.map(|micros| timestamp(micros, field)).transpose()
}

fn label(
    text: Option<String>,
    field: &'static str,
) -> Result<Option<TranscriptLabel>, DecodeModelError> {
    text.map(|text| {
        TranscriptLabel::try_new(text).map_err(|_| DecodeModelError::InvalidField(field))
    })
    .transpose()
}

fn session_id(id: String, field: &'static str) -> Result<TranscriptSessionId, DecodeModelError> {
    TranscriptSessionId::try_new(id).map_err(|_| DecodeModelError::InvalidField(field))
}

impl From<TranscriptTokens> for pb::AgentTranscriptTokens {
    fn from(tokens: TranscriptTokens) -> Self {
        Self {
            input: tokens.input.get(),
            cache_read: tokens.cache_read.get(),
            cache_write: tokens.cache_write.get(),
            output: tokens.output.get(),
        }
    }
}

fn decode_tokens(tokens: Option<pb::AgentTranscriptTokens>) -> TranscriptTokens {
    let tokens = tokens.unwrap_or_default();
    TranscriptTokens {
        input: TranscriptTokenCount::new(tokens.input),
        cache_read: TranscriptTokenCount::new(tokens.cache_read),
        cache_write: TranscriptTokenCount::new(tokens.cache_write),
        output: TranscriptTokenCount::new(tokens.output),
    }
}

impl From<TranscriptBacklog> for pb::AgentTranscriptBacklog {
    fn from(backlog: TranscriptBacklog) -> Self {
        Self {
            files_pending: backlog.files_pending,
            bytes_pending: backlog.bytes_pending,
            pass_running: backlog.pass_running,
        }
    }
}

fn decode_backlog(backlog: Option<pb::AgentTranscriptBacklog>) -> TranscriptBacklog {
    let backlog = backlog.unwrap_or_default();
    TranscriptBacklog {
        files_pending: backlog.files_pending,
        bytes_pending: backlog.bytes_pending,
        pass_running: backlog.pass_running,
    }
}

impl From<&TranscriptSessionRow> for pb::AgentTranscriptSession {
    fn from(row: &TranscriptSessionRow) -> Self {
        Self {
            id: row.id.to_string(),
            harness: encode_harness(row.account.harness),
            account: row.account.name.to_string(),
            project_id: row.project.as_ref().map(|project| project.id.to_string()),
            project_name: row.project.as_ref().map(|project| project.name.to_string()),
            cwd: row.cwd.as_ref().map(|cwd| cwd.as_ref().to_owned()),
            branch: row.branch.as_ref().map(ToString::to_string),
            title: row.title.as_ref().map(ToString::to_string),
            model: row.model.as_ref().map(ToString::to_string),
            started_at_unix_micros: row.started_at.map(Timestamp::as_microsecond),
            last_at_unix_micros: row.last_at.map(Timestamp::as_microsecond),
            turns: row.turns,
            active_micros: micros(row.active),
            waiting_micros: micros(row.waiting),
            tokens: Some(row.tokens.into()),
            tool_calls: row.counts.tool_calls,
            tool_failures: row.counts.tool_failures,
            api_retries: row.counts.api_retries,
            api_errors: row.counts.api_errors,
            interrupts: row.counts.interrupts,
            compactions: row.counts.compactions,
            subagents: row.subagents.subagents,
            subagent_tokens: Some(row.subagents.tokens.into()),
            subagent_tool_calls: row.subagents.tool_calls,
            subagent_tool_failures: row.subagents.tool_failures,
            subagent_api_retries: row.subagents.api_retries,
            subagent_api_errors: row.subagents.api_errors,
        }
    }
}

impl TryFrom<pb::AgentTranscriptSession> for TranscriptSessionRow {
    type Error = DecodeModelError;

    fn try_from(row: pb::AgentTranscriptSession) -> Result<Self, Self::Error> {
        let project = match (row.project_id, row.project_name) {
            (Some(id), Some(name)) => Some(TranscriptProject {
                id: ProjectId::try_new(id)
                    .map_err(|_| DecodeModelError::InvalidField("session.project_id"))?,
                name: ProjectName::try_new(name)
                    .map_err(|_| DecodeModelError::InvalidField("session.project_name"))?,
            }),
            _ => None,
        };
        Ok(Self {
            id: session_id(row.id, "session.id")?,
            account: TranscriptAccount {
                harness: decode_harness(row.harness),
                name: ClaudeAccountName::try_new(row.account)
                    .map_err(|_| DecodeModelError::InvalidField("session.account"))?,
            },
            project,
            cwd: row
                .cwd
                .map(AgentWorkingDirectory::try_new)
                .transpose()
                .map_err(|_| DecodeModelError::InvalidField("session.cwd"))?,
            branch: label(row.branch, "session.branch")?,
            title: label(row.title, "session.title")?,
            model: label(row.model, "session.model")?,
            started_at: optional_timestamp(row.started_at_unix_micros, "session.started_at")?,
            last_at: optional_timestamp(row.last_at_unix_micros, "session.last_at")?,
            turns: row.turns,
            active: Duration::from_micros(row.active_micros),
            waiting: Duration::from_micros(row.waiting_micros),
            tokens: decode_tokens(row.tokens),
            counts: TranscriptCounts {
                tool_calls: row.tool_calls,
                tool_failures: row.tool_failures,
                api_retries: row.api_retries,
                api_errors: row.api_errors,
                interrupts: row.interrupts,
                compactions: row.compactions,
            },
            subagents: TranscriptSubagentTotals {
                subagents: row.subagents,
                tokens: decode_tokens(row.subagent_tokens),
                tool_calls: row.subagent_tool_calls,
                tool_failures: row.subagent_tool_failures,
                api_retries: row.subagent_api_retries,
                api_errors: row.subagent_api_errors,
            },
        })
    }
}

impl From<&TranscriptIndexed<TranscriptSessionsPage>> for pb::ListAgentTranscriptsResponse {
    fn from(indexed: &TranscriptIndexed<TranscriptSessionsPage>) -> Self {
        Self {
            sessions: indexed.value.sessions.iter().map(Into::into).collect(),
            next_page_token: encode_page_token(indexed.value.next_page_token.as_ref()),
            backlog: Some(indexed.backlog.into()),
        }
    }
}

impl TryFrom<pb::ListAgentTranscriptsResponse> for TranscriptIndexed<TranscriptSessionsPage> {
    type Error = DecodeModelError;

    fn try_from(response: pb::ListAgentTranscriptsResponse) -> Result<Self, Self::Error> {
        Ok(Self {
            value: TranscriptSessionsPage {
                sessions: response
                    .sessions
                    .into_iter()
                    .map(TranscriptSessionRow::try_from)
                    .collect::<Result<_, _>>()?,
                next_page_token: decode_transcript_page_token(Some(response.next_page_token))?,
            },
            backlog: decode_backlog(response.backlog),
        })
    }
}

impl From<&TranscriptSearchHit> for pb::AgentTranscriptHit {
    fn from(hit: &TranscriptSearchHit) -> Self {
        Self {
            session: Some((&hit.session).into()),
            turn_index: hit.turn.get(),
            prompt_at_unix_micros: hit.prompt_at.as_microsecond(),
            prompt_snippet: hit.prompt_snippet.as_ref().map(ToString::to_string),
            answer_snippet: hit.answer_snippet.as_ref().map(ToString::to_string),
        }
    }
}

impl TryFrom<pb::AgentTranscriptHit> for TranscriptSearchHit {
    type Error = DecodeModelError;

    fn try_from(hit: pb::AgentTranscriptHit) -> Result<Self, Self::Error> {
        Ok(Self {
            session: hit
                .session
                .ok_or(DecodeModelError::MissingField("hit.session"))?
                .try_into()?,
            turn: TranscriptTurnIndex::new(hit.turn_index),
            prompt_at: timestamp(hit.prompt_at_unix_micros, "hit.prompt_at")?,
            prompt_snippet: hit.prompt_snippet.map(|text| TranscriptText::new(&text)),
            answer_snippet: hit.answer_snippet.map(|text| TranscriptText::new(&text)),
        })
    }
}

impl From<&TranscriptIndexed<TranscriptSearchPage>> for pb::SearchAgentTranscriptsResponse {
    fn from(indexed: &TranscriptIndexed<TranscriptSearchPage>) -> Self {
        Self {
            hits: indexed.value.hits.iter().map(Into::into).collect(),
            next_page_token: encode_page_token(indexed.value.next_page_token.as_ref()),
            backlog: Some(indexed.backlog.into()),
        }
    }
}

impl TryFrom<pb::SearchAgentTranscriptsResponse> for TranscriptIndexed<TranscriptSearchPage> {
    type Error = DecodeModelError;

    fn try_from(response: pb::SearchAgentTranscriptsResponse) -> Result<Self, Self::Error> {
        Ok(Self {
            value: TranscriptSearchPage {
                hits: response
                    .hits
                    .into_iter()
                    .map(TranscriptSearchHit::try_from)
                    .collect::<Result<_, _>>()?,
                next_page_token: decode_transcript_page_token(Some(response.next_page_token))?,
            },
            backlog: decode_backlog(response.backlog),
        })
    }
}

impl From<&TranscriptTurn> for pb::AgentTranscriptTurn {
    fn from(turn: &TranscriptTurn) -> Self {
        Self {
            index: turn.index.get(),
            prompt_at_unix_micros: turn.prompt_at.as_microsecond(),
            end_at_unix_micros: turn.end_at.as_microsecond(),
            waiting_before_micros: micros(turn.waiting_before),
            prompt: turn.prompt.to_string(),
            answer: turn.answer.as_ref().map(ToString::to_string),
            tool_calls: turn.tool_calls,
            tool_failures: turn.tool_failures,
            tokens: Some(turn.tokens.into()),
        }
    }
}

impl TryFrom<pb::AgentTranscriptTurn> for TranscriptTurn {
    type Error = DecodeModelError;

    fn try_from(turn: pb::AgentTranscriptTurn) -> Result<Self, Self::Error> {
        Ok(Self {
            index: TranscriptTurnIndex::new(turn.index),
            prompt_at: timestamp(turn.prompt_at_unix_micros, "turns.prompt_at")?,
            end_at: timestamp(turn.end_at_unix_micros, "turns.end_at")?,
            waiting_before: Duration::from_micros(turn.waiting_before_micros),
            prompt: TranscriptText::new(&turn.prompt),
            answer: turn.answer.map(|answer| TranscriptText::new(&answer)),
            answer_message_id: None,
            tool_calls: turn.tool_calls,
            tool_failures: turn.tool_failures,
            tokens: decode_tokens(turn.tokens),
        })
    }
}

impl From<&TranscriptSubagentRow> for pb::AgentTranscriptSubagent {
    fn from(subagent: &TranscriptSubagentRow) -> Self {
        Self {
            id: subagent.id.to_string(),
            agent_type: subagent.agent_type.as_ref().map(ToString::to_string),
            description: subagent.description.as_ref().map(ToString::to_string),
            model: subagent.model.as_ref().map(ToString::to_string),
            started_at_unix_micros: subagent.started_at.map(Timestamp::as_microsecond),
            last_at_unix_micros: subagent.last_at.map(Timestamp::as_microsecond),
            turns: subagent.turns,
            active_micros: micros(subagent.active),
            tokens: Some(subagent.tokens.into()),
            tool_calls: subagent.counts.tool_calls,
            tool_failures: subagent.counts.tool_failures,
            api_retries: subagent.counts.api_retries,
            api_errors: subagent.counts.api_errors,
            interrupts: subagent.counts.interrupts,
            compactions: subagent.counts.compactions,
        }
    }
}

impl TryFrom<pb::AgentTranscriptSubagent> for TranscriptSubagentRow {
    type Error = DecodeModelError;

    fn try_from(subagent: pb::AgentTranscriptSubagent) -> Result<Self, Self::Error> {
        Ok(Self {
            id: session_id(subagent.id, "subagents.id")?,
            agent_type: subagent
                .agent_type
                .map(AgentSubagentType::try_new)
                .transpose()
                .map_err(|_| DecodeModelError::InvalidField("subagents.agent_type"))?,
            description: label(subagent.description, "subagents.description")?,
            model: label(subagent.model, "subagents.model")?,
            started_at: optional_timestamp(
                subagent.started_at_unix_micros,
                "subagents.started_at",
            )?,
            last_at: optional_timestamp(subagent.last_at_unix_micros, "subagents.last_at")?,
            turns: subagent.turns,
            active: Duration::from_micros(subagent.active_micros),
            tokens: decode_tokens(subagent.tokens),
            counts: TranscriptCounts {
                tool_calls: subagent.tool_calls,
                tool_failures: subagent.tool_failures,
                api_retries: subagent.api_retries,
                api_errors: subagent.api_errors,
                interrupts: subagent.interrupts,
                compactions: subagent.compactions,
            },
        })
    }
}

/// The session as a response, its turns cut where they would outgrow
/// [`AGENT_TRANSCRIPT_TURNS_BYTES_MAX`]; a client reads on from after the last turn it got.
impl From<&TranscriptIndexed<TranscriptSessionDetail>> for pb::GetAgentTranscriptResponse {
    fn from(indexed: &TranscriptIndexed<TranscriptSessionDetail>) -> Self {
        let detail = &indexed.value;
        let mut bytes_left = AGENT_TRANSCRIPT_TURNS_BYTES_MAX;
        let mut turns = Vec::with_capacity(detail.turns.len());
        for turn in &detail.turns {
            let turn = pb::AgentTranscriptTurn::from(turn);
            let bytes = turn.encoded_len() + REPEATED_ELEMENT_OVERHEAD_BYTES;
            if bytes > bytes_left && !turns.is_empty() {
                break;
            }
            bytes_left = bytes_left.saturating_sub(bytes);
            turns.push(turn);
        }
        Self {
            session: Some((&detail.session).into()),
            turns,
            subagents: detail.subagents.iter().map(Into::into).collect(),
            backlog: Some(indexed.backlog.into()),
        }
    }
}

impl TryFrom<pb::GetAgentTranscriptResponse> for TranscriptIndexed<TranscriptSessionDetail> {
    type Error = DecodeModelError;

    fn try_from(response: pb::GetAgentTranscriptResponse) -> Result<Self, Self::Error> {
        Ok(Self {
            value: TranscriptSessionDetail {
                session: response
                    .session
                    .ok_or(DecodeModelError::MissingField("session"))?
                    .try_into()?,
                turns: response
                    .turns
                    .into_iter()
                    .map(TranscriptTurn::try_from)
                    .collect::<Result<_, _>>()?,
                subagents: response
                    .subagents
                    .into_iter()
                    .map(TranscriptSubagentRow::try_from)
                    .collect::<Result<_, _>>()?,
            },
            backlog: decode_backlog(response.backlog),
        })
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "test setup and assertions")]
mod tests {
    use super::*;

    fn row() -> TranscriptSessionRow {
        TranscriptSessionRow {
            id: TranscriptSessionId::try_new("session-1".to_owned()).unwrap(),
            account: TranscriptAccount {
                harness: AgentHarness::Codex,
                name: ClaudeAccountName::try_new("alt".to_owned()).unwrap(),
            },
            project: Some(TranscriptProject {
                id: ProjectId::try_new("APP".to_owned()).unwrap(),
                name: ProjectName::try_new("app".to_owned()).unwrap(),
            }),
            cwd: Some(AgentWorkingDirectory::try_new("/work/app".to_owned()).unwrap()),
            branch: TranscriptLabel::from_text("main"),
            title: TranscriptLabel::from_text("Ship it"),
            model: None,
            started_at: Some(Timestamp::from_second(1_700_000_000).unwrap()),
            last_at: Some(Timestamp::from_second(1_700_000_600).unwrap()),
            turns: 3,
            active: Duration::from_secs(90),
            waiting: Duration::from_secs(30),
            tokens: TranscriptTokens {
                input: TranscriptTokenCount::new(10),
                ..TranscriptTokens::ZERO
            },
            counts: TranscriptCounts {
                tool_calls: 4,
                ..TranscriptCounts::default()
            },
            subagents: TranscriptSubagentTotals {
                subagents: 1,
                ..TranscriptSubagentTotals::default()
            },
        }
    }

    fn turn(index: u32, text: &str) -> TranscriptTurn {
        TranscriptTurn {
            index: TranscriptTurnIndex::new(index),
            prompt_at: Timestamp::from_second(1_700_000_000).unwrap(),
            end_at: Timestamp::from_second(1_700_000_060).unwrap(),
            waiting_before: Duration::ZERO,
            prompt: TranscriptText::new(text),
            answer: Some(TranscriptText::new("done")),
            answer_message_id: None,
            tool_calls: 1,
            tool_failures: 0,
            tokens: TranscriptTokens::ZERO,
        }
    }

    #[test]
    fn pages_and_details_round_trip() {
        let page = TranscriptIndexed {
            value: TranscriptSessionsPage {
                sessions: vec![row()],
                next_page_token: TranscriptPageToken::try_new("t1.ab.1.2".to_owned()).ok(),
            },
            backlog: TranscriptBacklog {
                files_pending: 2,
                bytes_pending: 300,
                pass_running: true,
            },
        };
        let encoded = pb::ListAgentTranscriptsResponse::from(&page);
        assert_eq!(TranscriptIndexed::try_from(encoded), Ok(page));
        let detail = TranscriptIndexed {
            value: TranscriptSessionDetail {
                session: row(),
                turns: vec![turn(0, "first")],
                subagents: Vec::new(),
            },
            backlog: TranscriptBacklog::default(),
        };
        let encoded = pb::GetAgentTranscriptResponse::from(&detail);
        assert_eq!(TranscriptIndexed::try_from(encoded), Ok(detail));
    }

    #[test]
    fn a_detail_keeps_the_turns_that_fit_its_size_bound() {
        let long = "x".repeat(32 * 1024);
        let detail = TranscriptIndexed {
            value: TranscriptSessionDetail {
                session: row(),
                turns: (0..200).map(|index| turn(index, &long)).collect(),
                subagents: Vec::new(),
            },
            backlog: TranscriptBacklog::default(),
        };
        let encoded = pb::GetAgentTranscriptResponse::from(&detail);
        assert!(encoded.turns.len() < 200);
        assert!(encoded.encoded_len() <= AGENT_TRANSCRIPT_TURNS_BYTES_MAX + 64 * 1024);
        assert_eq!(
            encoded.turns.last().unwrap().index + 1,
            u32::try_from(encoded.turns.len()).unwrap()
        );
    }

    #[test]
    fn filters_read_empty_fields_as_absent_and_refuse_bad_names() {
        let filter = decode_transcript_filter(Some(pb::AgentTranscriptFilter {
            project: Some(String::new()),
            account: Some("wrk".to_owned()),
            harness: Some(pb::AgentHarness::Unspecified.into()),
            since: Some("24h".to_owned()),
            until: None,
        }))
        .unwrap();
        assert_eq!(filter.project, None);
        assert_eq!(filter.harness, None);
        assert_eq!(filter.since.as_deref(), Some("24h"));
        assert_eq!(decode_transcript_filter(Some((&filter).into())), Ok(filter));
        assert!(
            decode_transcript_filter(Some(pb::AgentTranscriptFilter {
                account: Some("-bad".to_owned()),
                ..pb::AgentTranscriptFilter::default()
            }))
            .is_err()
        );
    }
}
