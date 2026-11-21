//! This box's Claude Code and Codex sessions from the server's transcript index: rows with their
//! statistics, prompt and answer hits, or one session's turns and subagents.

use std::{fmt::Write as _, time::Duration};

use jiff::{Timestamp, tz::TimeZone};
use mimux_client::{RpcError, RpcErrorKind, request};
use mimux_models::{
    agents::{
        AgentHarness,
        transcripts::{
            TRANSCRIPT_SEARCH_HITS_PAGE_DEFAULT, TRANSCRIPT_SEARCH_HITS_PAGE_MAX,
            TRANSCRIPT_SESSIONS_PAGE_DEFAULT, TRANSCRIPT_SESSIONS_PAGE_MAX,
            TRANSCRIPT_TEXT_CHARS_SHOWN_MAX, TRANSCRIPT_TURNS_SHOWN_DEFAULT, TranscriptBacklog,
            TranscriptFilterRequest, TranscriptIndexed, TranscriptPageToken, TranscriptSearchPage,
            TranscriptSessionDetail, TranscriptSessionIdPrefix, TranscriptSessionRow,
            TranscriptSessionsPage, TranscriptSubagentRow, TranscriptText, TranscriptTextScope,
            TranscriptTokens, TranscriptTurn, TranscriptTurnRange,
        },
    },
    claude_usage::ClaudeAccountName,
};
use mimux_wire::{agents::encode_transcript_text_scope, pb};
use schemars::JsonSchema;
use serde::Deserialize;

use crate::{ToolError, connection::Server, vocabulary};

/// Cuts each prompt and answer a show prints, so a session's turns fit the caller's context.
const TEXT_CHARS_DEFAULT: u32 = 400;
const SESSION_ID_SHORT_CHARS: usize = 8;
const TITLE_CHARS_MAX: usize = 80;

#[derive(Debug, Deserialize, JsonSchema)]
pub(crate) struct Parameters {
    /// Search prompts and final answers for these words or "phrases".
    query: Option<String>,
    /// Show this session, by ID or unique prefix, with its turns.
    id: Option<String>,
    /// A project ID or name.
    project: Option<String>,
    /// An account name, such as main or wrk.
    account: Option<String>,
    harness: Option<Harness>,
    /// Active since an age (24h, 7d), a date, or an RFC 3339 time.
    since: Option<String>,
    /// Active until such a bound.
    until: Option<String>,
    /// Sessions up to 100, defaults to 25; hits up to 50, defaults to 20.
    limit: Option<u32>,
    /// The previous page's `next_page_token`.
    page_token: Option<String>,
    /// For query: which texts to search; defaults to both.
    #[serde(rename = "in")]
    scope: Option<Scope>,
    /// For id: cut each prompt and answer to 1 to 32768 characters; defaults to 400.
    chars: Option<u32>,
    /// For id: turns counted from 0, such as 4..10 (10 excluded) or 4..; defaults to 0..20.
    turns: Option<String>,
}

#[derive(Clone, Copy, Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
enum Harness {
    Claude,
    Codex,
}

#[derive(Clone, Copy, Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
enum Scope {
    Prompts,
    Answers,
    Both,
}

/// What the call asks of the index, decoded from the parameters.
#[derive(Debug, PartialEq)]
enum Request {
    List {
        filter: TranscriptFilterRequest,
        page_size: u32,
        page_token: Option<TranscriptPageToken>,
    },
    Search {
        query: String,
        scope: TranscriptTextScope,
        filter: TranscriptFilterRequest,
        page_size: u32,
        page_token: Option<TranscriptPageToken>,
    },
    Show {
        id: TranscriptSessionIdPrefix,
        turns: TranscriptTurnRange,
        chars: u32,
    },
}

impl TryFrom<Parameters> for Request {
    type Error = ToolError;

    fn try_from(parameters: Parameters) -> Result<Self, Self::Error> {
        refuse_stray_fields(&parameters)?;
        let invalid = |error: &dyn std::fmt::Display| ToolError::InvalidInput(error.to_string());
        if let Some(id) = parameters.id {
            let chars = parameters.chars.unwrap_or(TEXT_CHARS_DEFAULT);
            if !(1..=TRANSCRIPT_TEXT_CHARS_SHOWN_MAX).contains(&chars) {
                return Err(ToolError::InvalidInput(format!(
                    "chars is 1 to {TRANSCRIPT_TEXT_CHARS_SHOWN_MAX}"
                )));
            }
            return Ok(Self::Show {
                id: TranscriptSessionIdPrefix::try_new(id).map_err(|error| invalid(&error))?,
                turns: parameters
                    .turns
                    .as_deref()
                    .map_or(Ok(TranscriptTurnRange::DEFAULT), TranscriptTurnRange::parse)
                    .map_err(|error| invalid(&error))?,
                chars,
            });
        }
        let filter = TranscriptFilterRequest {
            project: parameters.project,
            account: parameters
                .account
                .map(ClaudeAccountName::try_new)
                .transpose()
                .map_err(|error| invalid(&error))?,
            harness: parameters.harness.map(|harness| match harness {
                Harness::Claude => AgentHarness::ClaudeCode,
                Harness::Codex => AgentHarness::Codex,
            }),
            since: parameters.since,
            until: parameters.until,
        };
        let page_token = parameters
            .page_token
            .map(TranscriptPageToken::try_new)
            .transpose()
            .map_err(|error| invalid(&error))?;
        let page_size = |default: usize, max: usize| {
            match parameters.limit {
                None => Ok(default),
                Some(limit) => usize::try_from(limit)
                    .ok()
                    .filter(|limit| (1..=max).contains(limit))
                    .ok_or_else(|| ToolError::InvalidInput(format!("limit is 1 to {max}"))),
            }
            // The page bounds are far below `u32::MAX`.
            .map(|size| u32::try_from(size).unwrap_or(u32::MAX))
        };
        Ok(match parameters.query {
            Some(query) => Self::Search {
                query,
                scope: match parameters.scope {
                    Some(Scope::Prompts) => TranscriptTextScope::Prompts,
                    Some(Scope::Answers) => TranscriptTextScope::Answers,
                    Some(Scope::Both) | None => TranscriptTextScope::PromptsAndAnswers,
                },
                filter,
                page_size: page_size(
                    TRANSCRIPT_SEARCH_HITS_PAGE_DEFAULT,
                    TRANSCRIPT_SEARCH_HITS_PAGE_MAX,
                )?,
                page_token,
            },
            None => Self::List {
                filter,
                page_size: page_size(
                    TRANSCRIPT_SESSIONS_PAGE_DEFAULT,
                    TRANSCRIPT_SESSIONS_PAGE_MAX,
                )?,
                page_token,
            },
        })
    }
}

/// Refuses the first field given that the call's mode does not read.
fn refuse_stray_fields(parameters: &Parameters) -> Result<(), ToolError> {
    let show = parameters.id.is_some();
    let search = parameters.query.is_some();
    if show && search {
        return Err(ToolError::InvalidInput(
            "give query to search or id to show, not both".to_owned(),
        ));
    }
    let listing_fields = [
        ("project", parameters.project.is_some()),
        ("account", parameters.account.is_some()),
        ("harness", parameters.harness.is_some()),
        ("since", parameters.since.is_some()),
        ("until", parameters.until.is_some()),
        ("limit", parameters.limit.is_some()),
        ("page_token", parameters.page_token.is_some()),
    ];
    let stray = if show {
        listing_fields
            .iter()
            .find(|(_, given)| *given)
            .map(|(field, _)| (*field, "without id"))
            .or_else(|| parameters.scope.is_some().then_some(("in", "with query")))
    } else {
        [
            ("chars", parameters.chars.is_some()),
            ("turns", parameters.turns.is_some()),
        ]
        .into_iter()
        .find(|(_, given)| *given)
        .map(|(field, _)| (field, "with id"))
        .or_else(|| (parameters.scope.is_some() && !search).then_some(("in", "with query")))
    };
    match stray {
        None => Ok(()),
        Some((field, mode)) => Err(ToolError::InvalidInput(format!(
            "{field} applies only {mode}; drop it"
        ))),
    }
}

pub(crate) async fn execute(server: &Server, parameters: Parameters) -> Result<String, ToolError> {
    let call = Request::try_from(parameters)?;
    let connection = server.connect().await?;
    let mut agents = connection.client.agents();
    let invalid = |source| ToolError::InvalidResponse {
        what: "transcripts",
        source,
    };
    match call {
        Request::List {
            filter,
            page_size,
            page_token,
        } => {
            let response = agents
                .list_agent_transcripts(request(pb::ListAgentTranscriptsRequest {
                    filter: Some((&filter).into()),
                    page_size,
                    page_token: page_token.map(|token| token.to_string()),
                }))
                .await
                .map_err(ToolError::rpc)?
                .into_inner();
            let listed =
                TranscriptIndexed::<TranscriptSessionsPage>::try_from(response).map_err(invalid)?;
            Ok(render_sessions(&listed, Timestamp::now()))
        }
        Request::Search {
            query,
            scope,
            filter,
            page_size,
            page_token,
        } => {
            let response = agents
                .search_agent_transcripts(request(pb::SearchAgentTranscriptsRequest {
                    filter: Some((&filter).into()),
                    query,
                    scope: encode_transcript_text_scope(scope),
                    page_size,
                    page_token: page_token.map(|token| token.to_string()),
                }))
                .await
                .map_err(ToolError::rpc)?
                .into_inner();
            let found =
                TranscriptIndexed::<TranscriptSearchPage>::try_from(response).map_err(invalid)?;
            Ok(render_hits(&found))
        }
        Request::Show { id, turns, chars } => {
            let response = agents
                .get_agent_transcript(request(pb::GetAgentTranscriptRequest {
                    session_id: id.to_string(),
                    turns_from: turns.from().get(),
                    turns_max: turns.count(),
                    text_chars_max: chars,
                }))
                .await
                .map_err(|status| {
                    let error = RpcError::from(status);
                    if error.kind() == RpcErrorKind::NotFound {
                        ToolError::Refused(format!(
                            "{}; list sessions with transcripts without id to find its ID",
                            error.message()
                        ))
                    } else {
                        ToolError::Rpc(error)
                    }
                })?
                .into_inner();
            let shown = TranscriptIndexed::<TranscriptSessionDetail>::try_from(response)
                .map_err(invalid)?;
            Ok(render_detail(&shown, turns))
        }
    }
}

/// One line per session, latest activity first, after the page and backlog headers.
fn render_sessions(listed: &TranscriptIndexed<TranscriptSessionsPage>, now: Timestamp) -> String {
    let page = &listed.value;
    let mut text = page_headers(page.next_page_token.as_ref(), listed.backlog);
    if page.sessions.is_empty() {
        text.push_str("no sessions match\n");
    }
    for row in &page.sessions {
        let _ = write!(text, "{} {}", short_id(row.id.as_ref()), agent_text(row));
        push_project(&mut text, row);
        if let Some(last_at) = row.last_at {
            let age = Duration::from_secs(
                u64::try_from(now.as_second() - last_at.as_second()).unwrap_or(0),
            );
            let _ = write!(text, " age={}", duration_text(age));
        }
        push_session_stats(&mut text, row);
        if let Some(title) = &row.title {
            let _ = write!(
                text,
                " title={}",
                vocabulary::token_value(&truncated(title.as_ref(), TITLE_CHARS_MAX))
            );
        }
        text.push('\n');
    }
    text
}

/// Each matching turn's line, then its matching texts, indented.
fn render_hits(found: &TranscriptIndexed<TranscriptSearchPage>) -> String {
    let page = &found.value;
    let mut text = page_headers(page.next_page_token.as_ref(), found.backlog);
    if page.hits.is_empty() {
        text.push_str("no prompts or answers match\n");
    }
    for hit in &page.hits {
        let _ = write!(
            text,
            "{} turn={} at={}",
            short_id(hit.session.id.as_ref()),
            hit.turn.get(),
            time_text(hit.prompt_at)
        );
        push_project(&mut text, &hit.session);
        text.push('\n');
        for (label, snippet) in [
            ("prompt", &hit.prompt_snippet),
            ("answer", &hit.answer_snippet),
        ] {
            if let Some(snippet) = snippet {
                let line = snippet.as_ref().split_whitespace().collect::<Vec<_>>();
                let _ = writeln!(text, "  {label}: {}", line.join(" "));
            }
        }
    }
    text
}

/// The session's headers, then each turn with its prompt and answer, then its subagents.
fn render_detail(
    shown: &TranscriptIndexed<TranscriptSessionDetail>,
    requested: TranscriptTurnRange,
) -> String {
    let TranscriptSessionDetail {
        session,
        turns,
        subagents,
    } = &shown.value;
    let mut text = String::new();
    let _ = writeln!(text, "session: {}", session.id);
    let _ = writeln!(text, "agent: {}", agent_text(session));
    if let Some(project) = &session.project {
        let _ = writeln!(text, "project: {} {}", project.id, project.name);
    }
    let labels = [
        ("title", session.title.as_ref().map(ToString::to_string)),
        (
            "cwd",
            session.cwd.as_ref().map(|cwd| cwd.as_ref().to_owned()),
        ),
        ("branch", session.branch.as_ref().map(ToString::to_string)),
        ("model", session.model.as_ref().map(ToString::to_string)),
        ("started", session.started_at.map(time_text)),
        ("last", session.last_at.map(time_text)),
    ];
    for (label, value) in labels {
        if let Some(value) = value {
            let _ = writeln!(text, "{label}: {value}");
        }
    }
    text.push_str("stats:");
    push_session_stats(&mut text, session);
    text.push('\n');
    let _ = writeln!(text, "tokens: {}", tokens_text(session.tokens));
    let totals = &session.subagents;
    if totals.subagents > 0 {
        let _ = write!(
            text,
            "subagents: count={} tokens={}",
            totals.subagents,
            count_text(totals.tokens.total())
        );
        push_counts(
            &mut text,
            &[
                ("tools", totals.tool_calls),
                ("tool_errors", totals.tool_failures),
                ("retries", totals.api_retries),
                ("api_errors", totals.api_errors),
            ],
        );
        text.push('\n');
    }
    push_backlog(&mut text, shown.backlog);
    let next = turns.last().map(|turn| turn.index.get().saturating_add(1));
    if let Some(next) = next.filter(|next| *next < session.turns) {
        let _ = writeln!(
            text,
            "more_turns: turns={next}..{}",
            next.saturating_add(TRANSCRIPT_TURNS_SHOWN_DEFAULT)
                .min(session.turns)
        );
    }
    if turns.is_empty() && session.turns > 0 {
        let _ = writeln!(
            text,
            "turns: none from {}; the session has {}",
            requested.from().get(),
            session.turns
        );
    }
    for turn in turns {
        text.push('\n');
        push_turn(&mut text, turn);
    }
    if !subagents.is_empty() {
        text.push('\n');
    }
    for subagent in subagents {
        push_subagent(&mut text, subagent);
    }
    text
}

fn push_turn(text: &mut String, turn: &TranscriptTurn) {
    let _ = write!(
        text,
        "turn={} at={} active={} waited={}",
        turn.index.get(),
        time_text(turn.prompt_at),
        duration_text(turn.active()),
        duration_text(turn.waiting_before)
    );
    push_counts(
        text,
        &[
            ("tools", turn.tool_calls),
            ("tool_errors", turn.tool_failures),
        ],
    );
    let _ = writeln!(text, " tokens={}", count_text(turn.tokens.total()));
    push_text(text, "prompt", &turn.prompt);
    if let Some(answer) = &turn.answer {
        push_text(text, "answer", answer);
    }
}

/// `  label: first line`, with later lines indented under it.
fn push_text(text: &mut String, label: &str, body: &TranscriptText) {
    let _ = write!(text, "  {label}:");
    for (index, line) in body.as_ref().lines().enumerate() {
        let indent = if index == 0 { " " } else { "    " };
        let _ = writeln!(text, "{indent}{line}");
    }
    if body.is_empty() {
        text.push('\n');
    }
}

fn push_subagent(text: &mut String, subagent: &TranscriptSubagentRow) {
    let _ = write!(text, "subagent={}", subagent.id);
    if let Some(agent_type) = &subagent.agent_type {
        let _ = write!(
            text,
            " type={}",
            vocabulary::token_value(agent_type.as_ref())
        );
    }
    let _ = write!(
        text,
        " turns={} active={} tokens={}",
        subagent.turns,
        duration_text(subagent.active),
        count_text(subagent.tokens.total())
    );
    let counts = &subagent.counts;
    push_counts(
        text,
        &[
            ("tools", counts.tool_calls),
            ("tool_errors", counts.tool_failures),
            ("retries", counts.api_retries),
            ("api_errors", counts.api_errors),
            ("interrupts", counts.interrupts),
            ("compactions", counts.compactions),
        ],
    );
    if let Some(description) = &subagent.description {
        let _ = write!(
            text,
            " description={}",
            vocabulary::token_value(description.as_ref())
        );
    }
    text.push('\n');
}

fn push_session_stats(text: &mut String, row: &TranscriptSessionRow) {
    let _ = write!(
        text,
        " turns={} active={} waiting={} tokens={}",
        row.turns,
        duration_text(row.active),
        duration_text(row.waiting),
        count_text(row.tokens.total())
    );
    let counts = &row.counts;
    push_counts(
        text,
        &[
            ("tools", counts.tool_calls),
            ("tool_errors", counts.tool_failures),
            ("retries", counts.api_retries),
            ("api_errors", counts.api_errors),
            ("interrupts", counts.interrupts),
            ("compactions", counts.compactions),
            ("subagents", row.subagents.subagents),
        ],
    );
}

/// ` key=N` for each count above zero.
fn push_counts(text: &mut String, counts: &[(&str, u64)]) {
    for (key, count) in counts {
        if *count > 0 {
            let _ = write!(text, " {key}={count}");
        }
    }
}

fn push_project(text: &mut String, row: &TranscriptSessionRow) {
    if let Some(project) = &row.project {
        let _ = write!(text, " project={}", project.id);
    }
}

fn page_headers(token: Option<&TranscriptPageToken>, backlog: TranscriptBacklog) -> String {
    let mut text = String::new();
    if let Some(token) = token {
        let _ = writeln!(text, "next_page_token: {token}");
    }
    push_backlog(&mut text, backlog);
    text
}

fn push_backlog(text: &mut String, backlog: TranscriptBacklog) {
    if backlog.files_pending > 0 {
        let _ = writeln!(
            text,
            "index: catching up, {} files and {} left, so this answer may be partial",
            backlog.files_pending,
            bytes_text(backlog.bytes_pending)
        );
    }
}

fn agent_text(row: &TranscriptSessionRow) -> String {
    format!(
        "{}/{}",
        vocabulary::harness_name(row.account.harness),
        row.account.name
    )
}

fn short_id(id: &str) -> &str {
    id.char_indices()
        .nth(SESSION_ID_SHORT_CHARS)
        .map_or(id, |(end, _)| &id[..end])
}

fn tokens_text(tokens: TranscriptTokens) -> String {
    format!(
        "total={} input={} cache_read={} cache_write={} output={}",
        count_text(tokens.total()),
        count_text(tokens.input.get()),
        count_text(tokens.cache_read.get()),
        count_text(tokens.cache_write.get()),
        count_text(tokens.output.get()),
    )
}

/// A moment in UTC to the minute, such as `2026-03-01T09:00Z`.
fn time_text(at: Timestamp) -> String {
    at.to_zoned(TimeZone::UTC)
        .strftime("%Y-%m-%dT%H:%MZ")
        .to_string()
}

/// The two largest units, such as `2d03h`, `1h05m`, `12m`, or `45s`.
fn duration_text(duration: Duration) -> String {
    let seconds = duration.as_secs();
    let (days, hours, minutes) = (seconds / 86_400, seconds / 3_600 % 24, seconds / 60 % 60);
    match (days, hours, minutes) {
        (0, 0, 0) => format!("{seconds}s"),
        (0, 0, minutes) => format!("{minutes}m"),
        (0, hours, minutes) => format!("{hours}h{minutes:02}m"),
        (days, hours, _) => format!("{days}d{hours:02}h"),
    }
}

/// A count with at most three significant digits and a unit suffix, such as `1.2k` or `34M`.
fn count_text(count: u64) -> String {
    scaled(count, &["", "k", "M", "B", "T"])
}

fn bytes_text(bytes: u64) -> String {
    scaled(bytes, &[" B", " KB", " MB", " GB", " TB"])
}

#[expect(
    clippy::cast_precision_loss,
    reason = "the shown value keeps at most two significant digits past the unit"
)]
fn scaled(value: u64, units: &[&str]) -> String {
    let mut unit = 0;
    let mut divisor = 1_u64;
    while unit + 1 < units.len() && value >= divisor.saturating_mul(1000) {
        divisor = divisor.saturating_mul(1000);
        unit += 1;
    }
    let suffix = units.get(unit).copied().unwrap_or_default();
    if unit == 0 {
        return format!("{value}{suffix}");
    }
    let shown = value as f64 / divisor as f64;
    if shown >= 999.5 && unit + 1 < units.len() {
        return format!("1.0{}", units.get(unit + 1).copied().unwrap_or_default());
    }
    if shown < 9.95 {
        format!("{shown:.1}{suffix}")
    } else {
        format!("{shown:.0}{suffix}")
    }
}

fn truncated(text: &str, chars_max: usize) -> String {
    match text.char_indices().nth(chars_max) {
        Some((end, _)) => format!("{}…", text[..end].trim_end()),
        None => text.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use mimux_models::{
        ProjectId, ProjectName,
        agents::{
            AgentSubagentType,
            transcripts::{
                TranscriptAccount, TranscriptCounts, TranscriptLabel, TranscriptProject,
                TranscriptSearchHit, TranscriptSessionId, TranscriptSubagentTotals,
                TranscriptTokenCount, TranscriptTurnIndex,
            },
        },
    };
    use serde_json::{Value, json};

    use super::*;

    const STARTED_AT_SECONDS: i64 = 1_772_355_600;

    fn at(minutes: i64) -> Timestamp {
        Timestamp::from_second(STARTED_AT_SECONDS + minutes * 60).unwrap()
    }

    fn decode(arguments: Value) -> Result<Request, String> {
        let parameters: Parameters = serde_json::from_value(arguments).unwrap();
        Request::try_from(parameters).map_err(|error| error.to_string())
    }

    fn tokens(input: u64, cache_read: u64, output: u64) -> TranscriptTokens {
        TranscriptTokens {
            input: TranscriptTokenCount::new(input),
            cache_read: TranscriptTokenCount::new(cache_read),
            cache_write: TranscriptTokenCount::new(0),
            output: TranscriptTokenCount::new(output),
        }
    }

    fn row(id: &str) -> TranscriptSessionRow {
        TranscriptSessionRow {
            id: TranscriptSessionId::try_new(id.to_owned()).unwrap(),
            account: TranscriptAccount {
                harness: AgentHarness::Codex,
                name: ClaudeAccountName::try_new("wrk".to_owned()).unwrap(),
            },
            project: Some(TranscriptProject {
                id: ProjectId::try_new("ORC".to_owned()).unwrap(),
                name: ProjectName::try_new("Orchard".to_owned()).unwrap(),
            }),
            cwd: None,
            branch: None,
            title: TranscriptLabel::from_text("Graft the apple scions"),
            model: None,
            started_at: Some(at(0)),
            last_at: Some(at(40)),
            turns: 2,
            active: Duration::from_mins(25),
            waiting: Duration::from_mins(5),
            tokens: tokens(800, 120_000, 3_000),
            counts: TranscriptCounts {
                tool_calls: 9,
                tool_failures: 2,
                ..TranscriptCounts::default()
            },
            subagents: TranscriptSubagentTotals::default(),
        }
    }

    fn idle() -> TranscriptBacklog {
        TranscriptBacklog::default()
    }

    #[test]
    fn the_field_docs_state_the_bounds_decoding_applies() {
        let doc = crate::fixtures::field_doc::<Parameters>;
        assert!(doc("limit").contains(&format!(
            "Sessions up to {TRANSCRIPT_SESSIONS_PAGE_MAX}, defaults to {TRANSCRIPT_SESSIONS_PAGE_DEFAULT}; hits up to {TRANSCRIPT_SEARCH_HITS_PAGE_MAX}, defaults to {TRANSCRIPT_SEARCH_HITS_PAGE_DEFAULT}."
        )));
        assert!(doc("chars").contains(&format!(
            "1 to {TRANSCRIPT_TEXT_CHARS_SHOWN_MAX} characters; defaults to {TEXT_CHARS_DEFAULT}."
        )));
        assert!(
            doc("turns").contains(&format!("defaults to 0..{TRANSCRIPT_TURNS_SHOWN_DEFAULT}."))
        );
        assert!(decode(json!({"limit": TRANSCRIPT_SESSIONS_PAGE_MAX})).is_ok());
        assert!(decode(json!({"limit": TRANSCRIPT_SESSIONS_PAGE_MAX + 1})).is_err());
        assert!(
            decode(json!({"query": "x", "limit": TRANSCRIPT_SEARCH_HITS_PAGE_MAX + 1})).is_err()
        );
        assert!(decode(json!({"id": "5f1d", "chars": TRANSCRIPT_TEXT_CHARS_SHOWN_MAX})).is_ok());
        assert!(decode(json!({"id": "5f1d", "chars": 0})).is_err());
    }

    #[test]
    fn query_searches_id_shows_and_neither_lists() {
        assert_eq!(
            decode(json!({"harness": "codex", "since": "7d"})),
            Ok(Request::List {
                filter: TranscriptFilterRequest {
                    harness: Some(AgentHarness::Codex),
                    since: Some("7d".to_owned()),
                    ..TranscriptFilterRequest::default()
                },
                page_size: 25,
                page_token: None,
            })
        );
        assert!(matches!(
            decode(json!({"query": "graft", "in": "answers", "limit": 5})),
            Ok(Request::Search {
                scope: TranscriptTextScope::Answers,
                page_size: 5,
                ..
            })
        ));
        assert_eq!(
            decode(json!({"id": "5f1d", "turns": "4..10"})),
            Ok(Request::Show {
                id: TranscriptSessionIdPrefix::try_new("5f1d".to_owned()).unwrap(),
                turns: TranscriptTurnRange::parse("4..10").unwrap(),
                chars: TEXT_CHARS_DEFAULT,
            })
        );
    }

    #[test]
    fn fields_of_another_mode_are_refused_with_what_to_do() {
        assert_eq!(
            decode(json!({"query": "graft", "id": "5f1d"})),
            Err("give query to search or id to show, not both".to_owned())
        );
        assert_eq!(
            decode(json!({"id": "5f1d", "project": "ORC"})),
            Err("project applies only without id; drop it".to_owned())
        );
        assert_eq!(
            decode(json!({"turns": "0..5"})),
            Err("turns applies only with id; drop it".to_owned())
        );
        assert_eq!(
            decode(json!({"in": "prompts"})),
            Err("in applies only with query; drop it".to_owned())
        );
        assert!(decode(json!({"id": "5f1d", "turns": "9..3"})).is_err());
    }

    #[test]
    fn sessions_list_their_nonzero_statistics_after_the_page_headers() {
        let mut busy = row("5f1d2c3b-0000-4000-8000-000000000001");
        busy.counts.api_retries = 3;
        busy.subagents.subagents = 2;
        let mut bare = row("9a8b7c6d-0000-4000-8000-000000000002");
        bare.project = None;
        bare.title = None;
        bare.counts = TranscriptCounts::default();
        let listed = TranscriptIndexed {
            value: TranscriptSessionsPage {
                sessions: vec![busy, bare],
                next_page_token: TranscriptPageToken::try_new("s2.ab".to_owned()).ok(),
            },
            backlog: TranscriptBacklog {
                files_pending: 4,
                bytes_pending: 2_500_000_000,
                pass_running: true,
            },
        };

        assert_eq!(
            render_sessions(&listed, at(100)),
            "next_page_token: s2.ab\n\
             index: catching up, 4 files and 2.5 GB left, so this answer may be partial\n\
             5f1d2c3b codex/wrk project=ORC age=1h00m turns=2 active=25m waiting=5m tokens=124k tools=9 tool_errors=2 retries=3 subagents=2 title=\"Graft the apple scions\"\n\
             9a8b7c6d codex/wrk age=1h00m turns=2 active=25m waiting=5m tokens=124k\n"
        );
        let empty = TranscriptIndexed {
            value: TranscriptSessionsPage {
                sessions: Vec::new(),
                next_page_token: None,
            },
            backlog: idle(),
        };
        assert_eq!(render_sessions(&empty, at(0)), "no sessions match\n");
    }

    #[test]
    fn hits_name_the_turn_then_its_matching_texts() {
        let found = TranscriptIndexed {
            value: TranscriptSearchPage {
                hits: vec![TranscriptSearchHit {
                    session: row("5f1d2c3b-0000-4000-8000-000000000001"),
                    turn: TranscriptTurnIndex::new(1),
                    prompt_at: at(30),
                    prompt_snippet: None,
                    answer_snippet: Some(TranscriptText::new("the «apple»\ngraft took")),
                }],
                next_page_token: None,
            },
            backlog: idle(),
        };

        assert_eq!(
            render_hits(&found),
            "5f1d2c3b turn=1 at=2026-03-01T09:30Z project=ORC\n\
             \x20 answer: the «apple» graft took\n"
        );
    }

    #[test]
    fn details_show_headers_turns_and_subagents_with_the_next_range() {
        let mut session = row("5f1d2c3b-0000-4000-8000-000000000001");
        session.turns = 30;
        let turn = TranscriptTurn {
            index: TranscriptTurnIndex::new(4),
            prompt_at: at(10),
            end_at: at(22),
            waiting_before: Duration::from_mins(3),
            prompt: TranscriptText::new("Graft row 4\nthen row 5"),
            answer: Some(TranscriptText::new("Both rows are grafted.")),
            answer_message_id: None,
            tool_calls: 3,
            tool_failures: 0,
            tokens: tokens(10, 4_000, 200),
        };
        let shown = TranscriptIndexed {
            value: TranscriptSessionDetail {
                session,
                turns: vec![turn],
                subagents: vec![TranscriptSubagentRow {
                    id: TranscriptSessionId::try_new("agent-a1b2c3".to_owned()).unwrap(),
                    agent_type: AgentSubagentType::try_new("Explore".to_owned()).ok(),
                    description: TranscriptLabel::from_text("Survey the rows"),
                    model: None,
                    started_at: None,
                    last_at: None,
                    turns: 1,
                    active: Duration::from_mins(4),
                    tokens: tokens(5, 30_000, 90),
                    counts: TranscriptCounts {
                        tool_calls: 6,
                        ..TranscriptCounts::default()
                    },
                }],
            },
            backlog: idle(),
        };

        assert_eq!(
            render_detail(&shown, TranscriptTurnRange::parse("4..5").unwrap()),
            "session: 5f1d2c3b-0000-4000-8000-000000000001\n\
             agent: codex/wrk\n\
             project: ORC Orchard\n\
             title: Graft the apple scions\n\
             started: 2026-03-01T09:00Z\n\
             last: 2026-03-01T09:40Z\n\
             stats: turns=30 active=25m waiting=5m tokens=124k tools=9 tool_errors=2\n\
             tokens: total=124k input=800 cache_read=120k cache_write=0 output=3.0k\n\
             more_turns: turns=5..25\n\
             \n\
             turn=4 at=2026-03-01T09:10Z active=12m waited=3m tools=3 tokens=4.2k\n\
             \x20 prompt: Graft row 4\n\
             \x20   then row 5\n\
             \x20 answer: Both rows are grafted.\n\
             \n\
             subagent=agent-a1b2c3 type=Explore turns=1 active=4m tokens=30k tools=6 description=\"Survey the rows\"\n"
        );
    }
}
