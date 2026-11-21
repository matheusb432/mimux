//! Transcript answers as compact text sized for an agent's context.

use std::{fmt::Write as _, time::Duration};

use jiff::{Timestamp, tz::TimeZone};
use mimux_models::agents::transcripts::{
    TranscriptBacklog, TranscriptIndexed, TranscriptPageToken, TranscriptSearchPage,
    TranscriptSessionDetail, TranscriptSessionRow, TranscriptSessionsPage, TranscriptSubagentRow,
    TranscriptText, TranscriptTokens, TranscriptTurn, TranscriptTurnRange,
};

use super::super::threads::harness_name;

const SESSION_ID_SHORT_CHARS: usize = 8;
const TITLE_CHARS_MAX: usize = 60;
const SNIPPET_CHARS_MAX: usize = 240;
const LIST_HEADER: [&str; 13] = [
    "id",
    "agent",
    "project",
    "ago",
    "turns",
    "active",
    "waiting",
    "tokens",
    "tools/failed",
    "retries/errors",
    "interrupts",
    "compactions",
    "subagents",
];

/// One row per session under a header, the title last, then the next page and the backlog.
pub(super) fn sessions(
    listed: &TranscriptIndexed<TranscriptSessionsPage>,
    now: Timestamp,
) -> String {
    let page = &listed.value;
    let mut text = String::new();
    if page.sessions.is_empty() {
        text.push_str("no sessions match\n");
    } else {
        let rows = page
            .sessions
            .iter()
            .map(|row| session_cells(row, now))
            .collect::<Vec<_>>();
        let titles = page.sessions.iter().map(|row| {
            row.title
                .as_ref()
                .map_or_default(|title| truncated(title.as_ref(), TITLE_CHARS_MAX))
        });
        let header = LIST_HEADER.map(str::to_owned);
        let widths = column_widths(std::iter::once(&header).chain(&rows));
        push_row(&mut text, &header, &widths, "title");
        for (cells, title) in rows.iter().zip(titles) {
            push_row(&mut text, cells, &widths, &title);
        }
    }
    push_page_end(&mut text, page.next_page_token.as_ref(), listed.backlog);
    text
}

fn session_cells(row: &TranscriptSessionRow, now: Timestamp) -> [String; 13] {
    let counts = &row.counts;
    [
        short_id(row.id.as_ref()).to_owned(),
        agent_text(row),
        project_text(row),
        row.last_at.map_or_else(
            || "-".to_owned(),
            |last_at| duration_text(elapsed(last_at, now)),
        ),
        row.turns.to_string(),
        duration_text(row.active),
        duration_text(row.waiting),
        count_text(row.tokens.total()),
        format!("{}/{}", counts.tool_calls, counts.tool_failures),
        format!("{}/{}", counts.api_retries, counts.api_errors),
        counts.interrupts.to_string(),
        counts.compactions.to_string(),
        row.subagents.subagents.to_string(),
    ]
}

fn column_widths<'row>(rows: impl Iterator<Item = &'row [String; 13]>) -> [usize; 13] {
    let mut widths = [0; 13];
    for row in rows {
        for (width, cell) in widths.iter_mut().zip(row) {
            *width = (*width).max(cell.chars().count());
        }
    }
    widths
}

fn push_row(text: &mut String, cells: &[String; 13], widths: &[usize; 13], last: &str) {
    for (cell, width) in cells.iter().zip(widths) {
        let _ = write!(text, "{cell:<width$}  ");
    }
    text.push_str(last);
    let trimmed = text.trim_end().len();
    text.truncate(trimmed);
    text.push('\n');
}

/// One line per matching text: the session, turn, prompt time, which text, project, snippet.
pub(super) fn hits(found: &TranscriptIndexed<TranscriptSearchPage>, zone: &TimeZone) -> String {
    let page = &found.value;
    let mut text = String::new();
    if page.hits.is_empty() {
        text.push_str("no prompts or answers match\n");
    }
    for hit in &page.hits {
        let matched = [
            ("prompt", &hit.prompt_snippet),
            ("answer", &hit.answer_snippet),
        ];
        for (kind, snippet) in matched {
            let Some(snippet) = snippet else { continue };
            let _ = writeln!(
                text,
                "{} turn {}  {}  {kind}  {}  {}",
                short_id(hit.session.id.as_ref()),
                hit.turn.get(),
                local_time(hit.prompt_at, zone),
                project_text(&hit.session),
                truncated(&one_line(snippet.as_ref()), SNIPPET_CHARS_MAX),
            );
        }
    }
    push_page_end(&mut text, page.next_page_token.as_ref(), found.backlog);
    text
}

/// The session's statistics, then each turn with its prompt and answer, then its subagents.
pub(super) fn detail(
    shown: &TranscriptIndexed<TranscriptSessionDetail>,
    requested: TranscriptTurnRange,
    zone: &TimeZone,
) -> String {
    let TranscriptSessionDetail {
        session,
        turns,
        subagents,
    } = &shown.value;
    let mut text = String::new();
    push_session_header(&mut text, session, zone);
    for turn in turns {
        text.push('\n');
        push_turn(&mut text, turn, zone);
    }
    let next = turns.last().map_or(requested.from().get(), |turn| {
        turn.index.get().saturating_add(1)
    });
    if turns.is_empty() && session.turns > 0 {
        let _ = writeln!(
            text,
            "\nno turns from {}; the session has {}",
            requested.from().get(),
            session.turns
        );
    }
    if !subagents.is_empty() {
        let _ = writeln!(text, "\nsubagents:");
        for subagent in subagents {
            push_subagent(&mut text, subagent);
        }
    }
    if !turns.is_empty() && next < session.turns {
        let _ = writeln!(text, "more turns: --turns {next}..");
    }
    push_backlog(&mut text, shown.backlog);
    text
}

fn push_session_header(text: &mut String, session: &TranscriptSessionRow, zone: &TimeZone) {
    let _ = write!(text, "session {}  {}", session.id, agent_text(session));
    if let Some(project) = &session.project {
        let _ = write!(text, "  project {} ({})", project.id, project.name);
    }
    text.push('\n');
    if let Some(title) = &session.title {
        let _ = writeln!(text, "title: {title}");
    }
    let place = [
        session
            .cwd
            .as_ref()
            .map(|cwd| format!("cwd {}", cwd.as_ref())),
        session
            .branch
            .as_ref()
            .map(|branch| format!("branch {branch}")),
        session.model.as_ref().map(|model| format!("model {model}")),
    ];
    push_parts(text, place.into_iter().flatten());
    let times = [
        session
            .started_at
            .map(|at| format!("started {}", local_time(at, zone))),
        session
            .last_at
            .map(|at| format!("last {}", local_time(at, zone))),
    ];
    push_parts(text, times.into_iter().flatten());
    let counts = &session.counts;
    let _ = writeln!(
        text,
        "turns {}  active {}  waiting {}  tokens {}",
        session.turns,
        duration_text(session.active),
        duration_text(session.waiting),
        tokens_text(session.tokens),
    );
    let _ = writeln!(
        text,
        "tools {} ({} failed)  api retries {}, errors {}  interrupts {}  compactions {}",
        counts.tool_calls,
        counts.tool_failures,
        counts.api_retries,
        counts.api_errors,
        counts.interrupts,
        counts.compactions,
    );
    let totals = &session.subagents;
    if totals.subagents > 0 {
        let _ = writeln!(
            text,
            "subagents {}: tokens {}  tools {} ({} failed)  api retries {}, errors {}",
            totals.subagents,
            tokens_text(totals.tokens),
            totals.tool_calls,
            totals.tool_failures,
            totals.api_retries,
            totals.api_errors,
        );
    }
}

fn push_parts(text: &mut String, parts: impl Iterator<Item = String>) {
    let line = parts.collect::<Vec<_>>().join("  ");
    if !line.is_empty() {
        let _ = writeln!(text, "{line}");
    }
}

fn push_turn(text: &mut String, turn: &TranscriptTurn, zone: &TimeZone) {
    let _ = writeln!(
        text,
        "turn {}  {}  active {}  waited {}  tools {} ({} failed)  tokens {}",
        turn.index.get(),
        local_time(turn.prompt_at, zone),
        duration_text(turn.active()),
        duration_text(turn.waiting_before),
        turn.tool_calls,
        turn.tool_failures,
        count_text(turn.tokens.total()),
    );
    push_text(text, "prompt", &turn.prompt);
    match &turn.answer {
        Some(answer) => push_text(text, "answer", answer),
        None => text.push_str("  answer: none\n"),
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
    let _ = write!(text, "  {}", subagent.id);
    if let Some(agent_type) = &subagent.agent_type {
        let _ = write!(text, "  {agent_type}");
    }
    let counts = &subagent.counts;
    let _ = write!(
        text,
        "  turns {}  active {}  tokens {}  tools {} ({} failed)",
        subagent.turns,
        duration_text(subagent.active),
        count_text(subagent.tokens.total()),
        counts.tool_calls,
        counts.tool_failures,
    );
    if counts.api_retries > 0 || counts.api_errors > 0 {
        let _ = write!(
            text,
            "  api retries {}, errors {}",
            counts.api_retries, counts.api_errors
        );
    }
    if let Some(description) = &subagent.description {
        let _ = write!(text, "  {description}");
    }
    text.push('\n');
}

fn push_page_end(
    text: &mut String,
    token: Option<&TranscriptPageToken>,
    backlog: TranscriptBacklog,
) {
    if let Some(token) = token {
        let _ = writeln!(text, "next page: --page-token {token}");
    }
    push_backlog(text, backlog);
}

fn push_backlog(text: &mut String, backlog: TranscriptBacklog) {
    if backlog.files_pending > 0 {
        let _ = writeln!(
            text,
            "index catching up: {} files, {} left",
            backlog.files_pending,
            bytes_text(backlog.bytes_pending)
        );
    }
}

fn agent_text(row: &TranscriptSessionRow) -> String {
    format!("{}/{}", harness_name(row.account.harness), row.account.name)
}

fn project_text(row: &TranscriptSessionRow) -> String {
    row.project
        .as_ref()
        .map_or_else(|| "-".to_owned(), |project| project.id.to_string())
}

fn short_id(id: &str) -> &str {
    id.char_indices()
        .nth(SESSION_ID_SHORT_CHARS)
        .map_or(id, |(end, _)| &id[..end])
}

fn tokens_text(tokens: TranscriptTokens) -> String {
    format!(
        "{} (input {}, cache read {}, cache write {}, output {})",
        count_text(tokens.total()),
        count_text(tokens.input.get()),
        count_text(tokens.cache_read.get()),
        count_text(tokens.cache_write.get()),
        count_text(tokens.output.get()),
    )
}

fn local_time(at: Timestamp, zone: &TimeZone) -> String {
    at.to_zoned(zone.clone())
        .strftime("%Y-%m-%d %H:%M")
        .to_string()
}

fn elapsed(from: Timestamp, to: Timestamp) -> Duration {
    Duration::from_secs(u64::try_from(to.as_second() - from.as_second()).unwrap_or(0))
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

/// A count with a unit suffix and at most three significant digits, such as `950`, `1.2k`,
/// `34M`.
fn count_text(count: u64) -> String {
    scaled(count, 1000, &["", "k", "M", "B", "T"])
}

fn bytes_text(bytes: u64) -> String {
    scaled(bytes, 1000, &[" B", " KB", " MB", " GB", " TB"])
}

#[expect(
    clippy::cast_precision_loss,
    reason = "the shown value keeps at most two significant digits past the unit"
)]
fn scaled(value: u64, base: u64, units: &[&str]) -> String {
    let mut unit = 0;
    let mut divisor = 1_u64;
    while unit + 1 < units.len() && value >= divisor.saturating_mul(base) {
        divisor = divisor.saturating_mul(base);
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

fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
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
            AgentHarness, AgentSubagentType, AgentWorkingDirectory,
            transcripts::{
                TranscriptAccount, TranscriptCounts, TranscriptLabel, TranscriptProject,
                TranscriptSearchHit, TranscriptSessionId, TranscriptSubagentTotals,
                TranscriptTokenCount, TranscriptTurnIndex,
            },
        },
        claude_usage::ClaudeAccountName,
    };

    use super::*;

    const STARTED_AT_SECONDS: i64 = 1_772_355_600;

    fn at(minutes: i64) -> Timestamp {
        Timestamp::from_second(STARTED_AT_SECONDS + minutes * 60).unwrap()
    }

    fn tokens(input: u64, cache_read: u64, output: u64) -> TranscriptTokens {
        TranscriptTokens {
            input: TranscriptTokenCount::new(input),
            cache_read: TranscriptTokenCount::new(cache_read),
            cache_write: TranscriptTokenCount::new(0),
            output: TranscriptTokenCount::new(output),
        }
    }

    fn row(id: &str, title: Option<&str>) -> TranscriptSessionRow {
        TranscriptSessionRow {
            id: TranscriptSessionId::try_new(id.to_owned()).unwrap(),
            account: TranscriptAccount {
                harness: AgentHarness::ClaudeCode,
                name: ClaudeAccountName::try_new("main".to_owned()).unwrap(),
            },
            project: Some(TranscriptProject {
                id: ProjectId::try_new("ORC".to_owned()).unwrap(),
                name: ProjectName::try_new("Orchard".to_owned()).unwrap(),
            }),
            cwd: AgentWorkingDirectory::try_new("/work/orchard".to_owned()).ok(),
            branch: TranscriptLabel::from_text("main"),
            title: title.and_then(TranscriptLabel::from_text),
            model: TranscriptLabel::from_text("claude-test"),
            started_at: Some(at(0)),
            last_at: Some(at(95)),
            turns: 3,
            active: Duration::from_mins(65),
            waiting: Duration::from_mins(30),
            tokens: tokens(1_200, 2_400_000, 48_000),
            counts: TranscriptCounts {
                tool_calls: 140,
                tool_failures: 3,
                api_retries: 2,
                api_errors: 0,
                interrupts: 1,
                compactions: 0,
            },
            subagents: TranscriptSubagentTotals::default(),
        }
    }

    fn backlog(files_pending: u64, bytes_pending: u64) -> TranscriptBacklog {
        TranscriptBacklog {
            files_pending,
            bytes_pending,
            pass_running: files_pending > 0,
        }
    }

    fn turn(index: u32, prompt: &str, answer: Option<&str>) -> TranscriptTurn {
        TranscriptTurn {
            index: TranscriptTurnIndex::new(index),
            prompt_at: at(i64::from(index) * 30),
            end_at: at(i64::from(index) * 30 + 12),
            waiting_before: Duration::from_mins(if index == 0 { 0 } else { 18 }),
            prompt: TranscriptText::new(prompt),
            answer: answer.map(TranscriptText::new),
            answer_message_id: None,
            tool_calls: 4,
            tool_failures: 1,
            tokens: tokens(10, 9_000, 500),
        }
    }

    #[test]
    fn sessions_list_as_aligned_rows_with_the_next_page_and_backlog() {
        let mut untitled = row("9a8b7c6d-0000-4000-8000-000000000002", None);
        untitled.account.harness = AgentHarness::Codex;
        untitled.project = None;
        untitled.last_at = Some(at(-3 * 24 * 60));
        let listed = TranscriptIndexed {
            value: TranscriptSessionsPage {
                sessions: vec![
                    row(
                        "5f1d2c3b-0000-4000-8000-000000000001",
                        Some("Prune the pear trees before the frost arrives in the northern rows"),
                    ),
                    untitled,
                ],
                next_page_token: TranscriptPageToken::try_new("s2.ab".to_owned()).ok(),
            },
            backlog: backlog(12, 1_340_000_000),
        };

        assert_eq!(
            sessions(&listed, at(100)),
            "id        agent        project  ago    turns  active  waiting  tokens  tools/failed  retries/errors  interrupts  compactions  subagents  title\n\
             5f1d2c3b  claude/main  ORC      5m     3      1h05m   30m      2.4M    140/3         2/0             1           0            0          Prune the pear trees before the frost arrives in the norther…\n\
             9a8b7c6d  codex/main   -        3d01h  3      1h05m   30m      2.4M    140/3         2/0             1           0            0\n\
             next page: --page-token s2.ab\n\
             index catching up: 12 files, 1.3 GB left\n"
        );
        let empty = TranscriptIndexed {
            value: TranscriptSessionsPage {
                sessions: Vec::new(),
                next_page_token: None,
            },
            backlog: backlog(0, 0),
        };
        assert_eq!(sessions(&empty, at(0)), "no sessions match\n");
    }

    #[test]
    fn hits_print_one_line_per_matching_text() {
        let found = TranscriptIndexed {
            value: TranscriptSearchPage {
                hits: vec![TranscriptSearchHit {
                    session: row("5f1d2c3b-0000-4000-8000-000000000001", None),
                    turn: TranscriptTurnIndex::new(2),
                    prompt_at: at(60),
                    prompt_snippet: Some(TranscriptText::new("graft the «apple»\nscions")),
                    answer_snippet: Some(TranscriptText::new("the «apple» graft took")),
                }],
                next_page_token: None,
            },
            backlog: backlog(0, 0),
        };

        assert_eq!(
            hits(&found, &TimeZone::UTC),
            "5f1d2c3b turn 2  2026-03-01 10:00  prompt  ORC  graft the «apple» scions\n\
             5f1d2c3b turn 2  2026-03-01 10:00  answer  ORC  the «apple» graft took\n"
        );
    }

    #[test]
    fn details_show_statistics_turns_subagents_and_where_more_turns_start() {
        let mut session = row("5f1d2c3b-0000-4000-8000-000000000001", Some("Prune"));
        session.turns = 5;
        session.subagents = TranscriptSubagentTotals {
            subagents: 1,
            tokens: tokens(5, 300_000, 900),
            tool_calls: 12,
            tool_failures: 0,
            api_retries: 0,
            api_errors: 0,
        };
        let shown = TranscriptIndexed {
            value: TranscriptSessionDetail {
                session,
                turns: vec![
                    turn(
                        0,
                        "Which rows need pruning?\nList them.",
                        Some("Rows 3 and 7."),
                    ),
                    turn(1, "Prune them", None),
                ],
                subagents: vec![TranscriptSubagentRow {
                    id: TranscriptSessionId::try_new("agent-a1b2c3d4e5".to_owned()).unwrap(),
                    agent_type: AgentSubagentType::try_new("Explore".to_owned()).ok(),
                    description: TranscriptLabel::from_text("Survey the rows"),
                    model: None,
                    started_at: Some(at(1)),
                    last_at: Some(at(5)),
                    turns: 1,
                    active: Duration::from_secs(240),
                    tokens: tokens(5, 300_000, 900),
                    counts: TranscriptCounts {
                        tool_calls: 12,
                        ..TranscriptCounts::default()
                    },
                }],
            },
            backlog: backlog(0, 0),
        };

        assert_eq!(
            detail(&shown, TranscriptTurnRange::DEFAULT, &TimeZone::UTC),
            "session 5f1d2c3b-0000-4000-8000-000000000001  claude/main  project ORC (Orchard)\n\
             title: Prune\n\
             cwd /work/orchard  branch main  model claude-test\n\
             started 2026-03-01 09:00  last 2026-03-01 10:35\n\
             turns 5  active 1h05m  waiting 30m  tokens 2.4M (input 1.2k, cache read 2.4M, cache write 0, output 48k)\n\
             tools 140 (3 failed)  api retries 2, errors 0  interrupts 1  compactions 0\n\
             subagents 1: tokens 301k (input 5, cache read 300k, cache write 0, output 900)  tools 12 (0 failed)  api retries 0, errors 0\n\
             \n\
             turn 0  2026-03-01 09:00  active 12m  waited 0s  tools 4 (1 failed)  tokens 9.5k\n\
             \x20 prompt: Which rows need pruning?\n\
             \x20   List them.\n\
             \x20 answer: Rows 3 and 7.\n\
             \n\
             turn 1  2026-03-01 09:30  active 12m  waited 18m  tools 4 (1 failed)  tokens 9.5k\n\
             \x20 prompt: Prune them\n\
             \x20 answer: none\n\
             \n\
             subagents:\n\
             \x20 agent-a1b2c3d4e5  Explore  turns 1  active 4m  tokens 301k  tools 12 (0 failed)  Survey the rows\n\
             more turns: --turns 2..\n"
        );
        let past_the_end = TranscriptTurnRange::parse("9..").unwrap();
        let mut empty = shown.clone();
        empty.value.turns.clear();
        empty.value.subagents.clear();
        assert!(
            detail(&empty, past_the_end, &TimeZone::UTC)
                .ends_with("\nno turns from 9; the session has 5\n")
        );
    }

    #[test]
    fn counts_bytes_and_durations_stay_short() {
        let counts = [
            0,
            999,
            1_000,
            9_949,
            9_950,
            12_345,
            999_499,
            999_500,
            1_260_000_000,
        ];
        assert_eq!(
            counts.map(count_text),
            [
                "0", "999", "1.0k", "9.9k", "10k", "12k", "999k", "1.0M", "1.3B"
            ]
        );
        assert_eq!(bytes_text(512), "512 B");
        let durations = [45, 12 * 60, 3_900, 2 * 86_400 + 3 * 3_600];
        assert_eq!(
            durations.map(|seconds| duration_text(Duration::from_secs(seconds))),
            ["45s", "12m", "1h05m", "2d03h"]
        );
    }
}
