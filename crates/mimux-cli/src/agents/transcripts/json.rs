//! The stable JSON shapes `--json` prints: durations in milliseconds, times in RFC 3339.

use std::time::Duration;

use jiff::Timestamp;
use mimux_models::agents::transcripts::{
    TranscriptBacklog, TranscriptIndexed, TranscriptSearchHit, TranscriptSearchPage,
    TranscriptSessionDetail, TranscriptSessionRow, TranscriptSessionsPage, TranscriptSubagentRow,
    TranscriptTokens, TranscriptTurn,
};
use serde::Serialize;

use super::super::threads::harness_name;

#[derive(Debug, Serialize)]
pub(super) struct Sessions {
    sessions: Vec<Session>,
    next_page_token: Option<String>,
    backlog: Backlog,
}

impl From<&TranscriptIndexed<TranscriptSessionsPage>> for Sessions {
    fn from(listed: &TranscriptIndexed<TranscriptSessionsPage>) -> Self {
        Self {
            sessions: listed.value.sessions.iter().map(Session::from).collect(),
            next_page_token: listed
                .value
                .next_page_token
                .as_ref()
                .map(ToString::to_string),
            backlog: listed.backlog.into(),
        }
    }
}

#[derive(Debug, Serialize)]
pub(super) struct Hits {
    hits: Vec<Hit>,
    next_page_token: Option<String>,
    backlog: Backlog,
}

impl From<&TranscriptIndexed<TranscriptSearchPage>> for Hits {
    fn from(found: &TranscriptIndexed<TranscriptSearchPage>) -> Self {
        Self {
            hits: found.value.hits.iter().map(Hit::from).collect(),
            next_page_token: found
                .value
                .next_page_token
                .as_ref()
                .map(ToString::to_string),
            backlog: found.backlog.into(),
        }
    }
}

#[derive(Debug, Serialize)]
pub(super) struct Detail {
    session: Session,
    turns: Vec<Turn>,
    subagents: Vec<Subagent>,
    backlog: Backlog,
}

impl From<&TranscriptIndexed<TranscriptSessionDetail>> for Detail {
    fn from(shown: &TranscriptIndexed<TranscriptSessionDetail>) -> Self {
        Self {
            session: Session::from(&shown.value.session),
            turns: shown.value.turns.iter().map(Turn::from).collect(),
            subagents: shown.value.subagents.iter().map(Subagent::from).collect(),
            backlog: shown.backlog.into(),
        }
    }
}

#[derive(Debug, Serialize)]
struct Session {
    id: String,
    harness: &'static str,
    account: String,
    project_id: Option<String>,
    project_name: Option<String>,
    cwd: Option<String>,
    branch: Option<String>,
    title: Option<String>,
    model: Option<String>,
    started_at: Option<String>,
    last_at: Option<String>,
    turns: u32,
    active_ms: u64,
    waiting_ms: u64,
    tokens: Tokens,
    tool_calls: u64,
    tool_failures: u64,
    api_retries: u64,
    api_errors: u64,
    interrupts: u64,
    compactions: u64,
    subagents: SubagentTotals,
}

impl From<&TranscriptSessionRow> for Session {
    fn from(row: &TranscriptSessionRow) -> Self {
        Self {
            id: row.id.to_string(),
            harness: harness_name(row.account.harness),
            account: row.account.name.to_string(),
            project_id: row.project.as_ref().map(|project| project.id.to_string()),
            project_name: row.project.as_ref().map(|project| project.name.to_string()),
            cwd: row.cwd.as_ref().map(|cwd| cwd.as_ref().to_owned()),
            branch: row.branch.as_ref().map(ToString::to_string),
            title: row.title.as_ref().map(ToString::to_string),
            model: row.model.as_ref().map(ToString::to_string),
            started_at: row.started_at.map(time),
            last_at: row.last_at.map(time),
            turns: row.turns,
            active_ms: milliseconds(row.active),
            waiting_ms: milliseconds(row.waiting),
            tokens: row.tokens.into(),
            tool_calls: row.counts.tool_calls,
            tool_failures: row.counts.tool_failures,
            api_retries: row.counts.api_retries,
            api_errors: row.counts.api_errors,
            interrupts: row.counts.interrupts,
            compactions: row.counts.compactions,
            subagents: SubagentTotals {
                count: row.subagents.subagents,
                tokens: row.subagents.tokens.into(),
                tool_calls: row.subagents.tool_calls,
                tool_failures: row.subagents.tool_failures,
                api_retries: row.subagents.api_retries,
                api_errors: row.subagents.api_errors,
            },
        }
    }
}

#[derive(Debug, Serialize)]
struct SubagentTotals {
    count: u64,
    tokens: Tokens,
    tool_calls: u64,
    tool_failures: u64,
    api_retries: u64,
    api_errors: u64,
}

#[derive(Debug, Serialize)]
struct Tokens {
    total: u64,
    input: u64,
    cache_read: u64,
    cache_write: u64,
    output: u64,
}

impl From<TranscriptTokens> for Tokens {
    fn from(tokens: TranscriptTokens) -> Self {
        Self {
            total: tokens.total(),
            input: tokens.input.get(),
            cache_read: tokens.cache_read.get(),
            cache_write: tokens.cache_write.get(),
            output: tokens.output.get(),
        }
    }
}

#[derive(Debug, Serialize)]
struct Hit {
    session: Session,
    turn: u32,
    prompt_at: String,
    prompt_snippet: Option<String>,
    answer_snippet: Option<String>,
}

impl From<&TranscriptSearchHit> for Hit {
    fn from(hit: &TranscriptSearchHit) -> Self {
        Self {
            session: Session::from(&hit.session),
            turn: hit.turn.get(),
            prompt_at: time(hit.prompt_at),
            prompt_snippet: hit.prompt_snippet.as_ref().map(ToString::to_string),
            answer_snippet: hit.answer_snippet.as_ref().map(ToString::to_string),
        }
    }
}

#[derive(Debug, Serialize)]
struct Turn {
    index: u32,
    prompt_at: String,
    end_at: String,
    active_ms: u64,
    waiting_before_ms: u64,
    prompt: String,
    answer: Option<String>,
    tool_calls: u64,
    tool_failures: u64,
    tokens: Tokens,
}

impl From<&TranscriptTurn> for Turn {
    fn from(turn: &TranscriptTurn) -> Self {
        Self {
            index: turn.index.get(),
            prompt_at: time(turn.prompt_at),
            end_at: time(turn.end_at),
            active_ms: milliseconds(turn.active()),
            waiting_before_ms: milliseconds(turn.waiting_before),
            prompt: turn.prompt.to_string(),
            answer: turn.answer.as_ref().map(ToString::to_string),
            tool_calls: turn.tool_calls,
            tool_failures: turn.tool_failures,
            tokens: turn.tokens.into(),
        }
    }
}

#[derive(Debug, Serialize)]
struct Subagent {
    id: String,
    agent_type: Option<String>,
    description: Option<String>,
    model: Option<String>,
    started_at: Option<String>,
    last_at: Option<String>,
    turns: u32,
    active_ms: u64,
    tokens: Tokens,
    tool_calls: u64,
    tool_failures: u64,
    api_retries: u64,
    api_errors: u64,
    interrupts: u64,
    compactions: u64,
}

impl From<&TranscriptSubagentRow> for Subagent {
    fn from(subagent: &TranscriptSubagentRow) -> Self {
        Self {
            id: subagent.id.to_string(),
            agent_type: subagent.agent_type.as_ref().map(ToString::to_string),
            description: subagent.description.as_ref().map(ToString::to_string),
            model: subagent.model.as_ref().map(ToString::to_string),
            started_at: subagent.started_at.map(time),
            last_at: subagent.last_at.map(time),
            turns: subagent.turns,
            active_ms: milliseconds(subagent.active),
            tokens: subagent.tokens.into(),
            tool_calls: subagent.counts.tool_calls,
            tool_failures: subagent.counts.tool_failures,
            api_retries: subagent.counts.api_retries,
            api_errors: subagent.counts.api_errors,
            interrupts: subagent.counts.interrupts,
            compactions: subagent.counts.compactions,
        }
    }
}

#[derive(Debug, Serialize)]
struct Backlog {
    files_pending: u64,
    bytes_pending: u64,
    pass_running: bool,
}

impl From<TranscriptBacklog> for Backlog {
    fn from(backlog: TranscriptBacklog) -> Self {
        Self {
            files_pending: backlog.files_pending,
            bytes_pending: backlog.bytes_pending,
            pass_running: backlog.pass_running,
        }
    }
}

fn time(at: Timestamp) -> String {
    at.to_string()
}

fn milliseconds(duration: Duration) -> u64 {
    u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
}
