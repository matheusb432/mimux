//! The transcript index from the command line: list sessions with their statistics, search their
//! prompts and final answers, and show one session's turns and subagents.

mod json;
mod text;

use clap::{Args, Subcommand, ValueEnum};
use mimux_client::request;
use mimux_models::{
    agents::{
        AgentHarness,
        transcripts::{
            TRANSCRIPT_SEARCH_HITS_PAGE_DEFAULT, TRANSCRIPT_SEARCH_HITS_PAGE_MAX,
            TRANSCRIPT_SESSIONS_PAGE_DEFAULT, TRANSCRIPT_SESSIONS_PAGE_MAX,
            TRANSCRIPT_TEXT_CHARS_SHOWN_MAX, TranscriptFilterRequest, TranscriptIndexed,
            TranscriptPageToken, TranscriptSearchPage, TranscriptSessionDetail,
            TranscriptSessionIdPrefix, TranscriptSessionsPage, TranscriptTextScope,
            TranscriptTurnRange,
        },
    },
    claude_usage::ClaudeAccountName,
    connections::ConfiguredServerPort,
};
use mimux_wire::{agents::encode_transcript_text_scope, pb};

use crate::{
    error::Error,
    output::{ExitCode, Outcome},
    rpc,
};

/// Prompts and answers `show` prints are cut to this many characters unless `--chars` says
/// otherwise, so a session's turns fit an agent's context.
const SHOW_TEXT_CHARS_DEFAULT: u32 = 400;

#[derive(Debug, Args)]
pub(super) struct Arguments {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// List sessions, latest activity first, with their turns, active and waiting time, tokens,
    /// tool calls and failures, API retries and errors, interrupts, compactions, and subagents.
    List {
        #[command(flatten)]
        filter: FilterArguments,
        #[command(flatten)]
        page: PageArguments,
        #[arg(long)]
        json: bool,
    },
    /// Search prompts and final answers, latest prompt first. Words match the words they start;
    /// "quoted phrases" match whole; every term must match; case and diacritics are ignored.
    Search {
        query: String,
        /// Which texts to search.
        #[arg(long = "in", value_enum, default_value_t = SearchScope::Both)]
        scope: SearchScope,
        #[command(flatten)]
        filter: FilterArguments,
        #[command(flatten)]
        page: PageArguments,
        #[arg(long)]
        json: bool,
    },
    /// Show one session's statistics, a range of its turns, and its subagents.
    Show {
        /// The session ID, or a prefix of exactly one session's ID.
        #[arg(value_parser = parse_session_prefix)]
        id: TranscriptSessionIdPrefix,
        /// The turns to show, counted from 0: `4..10` up to but excluding 10, `4..`, or `4`.
        #[arg(long, default_value = "0..")]
        turns: TranscriptTurnRange,
        /// Cut each prompt and answer to this many characters.
        #[arg(long, default_value_t = SHOW_TEXT_CHARS_DEFAULT, value_parser = parse_chars)]
        chars: u32,
        #[arg(long)]
        json: bool,
    },
}

#[derive(Clone, Copy, Debug, ValueEnum)]
enum SearchScope {
    Prompts,
    Answers,
    Both,
}

impl From<SearchScope> for TranscriptTextScope {
    fn from(scope: SearchScope) -> Self {
        match scope {
            SearchScope::Prompts => Self::Prompts,
            SearchScope::Answers => Self::Answers,
            SearchScope::Both => Self::PromptsAndAnswers,
        }
    }
}

#[derive(Debug, Args)]
struct FilterArguments {
    /// A registered project's ID or name: sessions started in its directory, under it, or in its
    /// worktrees.
    #[arg(long)]
    project: Option<String>,
    /// An account name, such as `main` or the suffix of a home like `~/.claude-wrk`.
    #[arg(long, value_parser = parse_account)]
    account: Option<ClaudeAccountName>,
    /// `claude` or `codex`.
    #[arg(long, value_parser = super::threads::parse_harness)]
    harness: Option<AgentHarness>,
    /// Sessions active since an age such as `90m`, `24h`, `7d`, or `2w`, an RFC 3339 time, or
    /// a date or local time.
    #[arg(long)]
    since: Option<String>,
    /// Sessions active until such a bound; a date includes its whole day.
    #[arg(long)]
    until: Option<String>,
}

impl From<FilterArguments> for TranscriptFilterRequest {
    fn from(filter: FilterArguments) -> Self {
        Self {
            project: filter.project,
            account: filter.account,
            harness: filter.harness,
            since: filter.since,
            until: filter.until,
        }
    }
}

#[derive(Debug, Args)]
struct PageArguments {
    /// How many sessions to list, up to 100, or hits to find, up to 50; defaults to 25 sessions
    /// or 20 hits.
    #[arg(long)]
    limit: Option<u32>,
    /// Continue after the page that printed this token, with the same filters.
    #[arg(long, value_parser = parse_page_token)]
    page_token: Option<TranscriptPageToken>,
}

impl PageArguments {
    fn page_size(&self, default: usize, max: usize) -> Result<u32, Error> {
        let limit = self.limit.map_or(default, |limit| limit as usize);
        if (1..=max).contains(&limit) {
            // The page bounds are far below `u32::MAX`.
            Ok(u32::try_from(limit).unwrap_or(u32::MAX))
        } else {
            Err(Error::InvalidInvocation(format!("--limit is 1 to {max}")))
        }
    }

    fn token(&self) -> Option<String> {
        self.page_token.as_ref().map(ToString::to_string)
    }
}

fn parse_account(value: &str) -> Result<ClaudeAccountName, String> {
    ClaudeAccountName::try_new(value.to_owned()).map_err(|error| error.to_string())
}

fn parse_page_token(value: &str) -> Result<TranscriptPageToken, String> {
    TranscriptPageToken::try_new(value.to_owned()).map_err(|error| error.to_string())
}

fn parse_session_prefix(value: &str) -> Result<TranscriptSessionIdPrefix, String> {
    TranscriptSessionIdPrefix::try_new(value.to_owned()).map_err(|error| error.to_string())
}

fn parse_chars(value: &str) -> Result<u32, String> {
    value
        .parse()
        .ok()
        .filter(|chars| (1..=TRANSCRIPT_TEXT_CHARS_SHOWN_MAX).contains(chars))
        .ok_or_else(|| format!("--chars is 1 to {TRANSCRIPT_TEXT_CHARS_SHOWN_MAX}"))
}

fn invalid_response(error: &mimux_wire::DecodeModelError) -> Error {
    Error::Unexpected(format!("Mimux sent an invalid transcript answer: {error}"))
}

fn print<Text, Json: serde::Serialize>(
    json: bool,
    text: Text,
    shape: impl FnOnce() -> Json,
) -> Result<Outcome, Error>
where
    Text: FnOnce() -> String,
{
    if json {
        Outcome::json(ExitCode::Success, &shape())
    } else {
        Ok(Outcome::success(text()))
    }
}

pub(super) async fn run(
    port: ConfiguredServerPort,
    arguments: Arguments,
) -> Result<Outcome, Error> {
    let now = jiff::Timestamp::now();
    let zone = jiff::tz::TimeZone::system();
    match arguments.command {
        Command::List { filter, page, json } => {
            let page_size = page.page_size(
                TRANSCRIPT_SESSIONS_PAGE_DEFAULT,
                TRANSCRIPT_SESSIONS_PAGE_MAX,
            )?;
            let client = rpc::connect(port).await?;
            let response = client
                .agents()
                .list_agent_transcripts(request(pb::ListAgentTranscriptsRequest {
                    filter: Some((&TranscriptFilterRequest::from(filter)).into()),
                    page_size,
                    page_token: page.token(),
                }))
                .await
                .map_err(|status| rpc::error(&status))?
                .into_inner();
            let listed = TranscriptIndexed::<TranscriptSessionsPage>::try_from(response)
                .map_err(|error| invalid_response(&error))?;
            print(
                json,
                || text::sessions(&listed, now),
                || json::Sessions::from(&listed),
            )
        }
        Command::Search {
            query,
            scope,
            filter,
            page,
            json,
        } => {
            let page_size = page.page_size(
                TRANSCRIPT_SEARCH_HITS_PAGE_DEFAULT,
                TRANSCRIPT_SEARCH_HITS_PAGE_MAX,
            )?;
            let client = rpc::connect(port).await?;
            let response = client
                .agents()
                .search_agent_transcripts(request(pb::SearchAgentTranscriptsRequest {
                    filter: Some((&TranscriptFilterRequest::from(filter)).into()),
                    query,
                    scope: encode_transcript_text_scope(scope.into()),
                    page_size,
                    page_token: page.token(),
                }))
                .await
                .map_err(|status| rpc::error(&status))?
                .into_inner();
            let found = TranscriptIndexed::<TranscriptSearchPage>::try_from(response)
                .map_err(|error| invalid_response(&error))?;
            print(
                json,
                || text::hits(&found, &zone),
                || json::Hits::from(&found),
            )
        }
        Command::Show {
            id,
            turns,
            chars,
            json,
        } => {
            let client = rpc::connect(port).await?;
            let response = client
                .agents()
                .get_agent_transcript(request(pb::GetAgentTranscriptRequest {
                    session_id: id.to_string(),
                    turns_from: turns.from().get(),
                    turns_max: turns.count(),
                    text_chars_max: chars,
                }))
                .await
                .map_err(|status| rpc::error(&status))?
                .into_inner();
            let shown = TranscriptIndexed::<TranscriptSessionDetail>::try_from(response)
                .map_err(|error| invalid_response(&error))?;
            print(
                json,
                || text::detail(&shown, turns, &zone),
                || json::Detail::from(&shown),
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use clap::Parser as _;

    use super::*;

    #[derive(Debug, clap::Parser)]
    struct Harness {
        #[command(subcommand)]
        command: Command,
    }

    fn parse(arguments: &[&str]) -> Result<Command, clap::Error> {
        Harness::try_parse_from(std::iter::once("transcripts").chain(arguments.iter().copied()))
            .map(|harness| harness.command)
    }

    #[test]
    fn filters_pages_and_ranges_are_read_before_any_request() {
        let (scope, filter, page) = match parse(&[
            "search",
            "deploy",
            "--in",
            "answers",
            "--harness",
            "codex",
            "--account",
            "wrk",
            "--since",
            "7d",
            "--limit",
            "5",
        ]) {
            Ok(Command::Search {
                scope,
                filter,
                page,
                ..
            }) => Some((scope, filter, page)),
            _ => None,
        }
        .unwrap();
        assert!(matches!(scope, SearchScope::Answers));
        assert_eq!(filter.harness, Some(AgentHarness::Codex));
        assert_eq!(
            filter.account.map(|account| account.to_string()).as_deref(),
            Some("wrk")
        );
        assert_eq!(page.page_size(20, 50).ok(), Some(5));
        let (turns, chars) = match parse(&["show", "5f1d", "--turns", "3..9"]) {
            Ok(Command::Show { turns, chars, .. }) => Some((turns, chars)),
            _ => None,
        }
        .unwrap();
        assert_eq!(
            (turns.from().get(), turns.count(), chars),
            (3, 6, SHOW_TEXT_CHARS_DEFAULT)
        );
        assert!(parse(&["show", "5f1d", "--chars", "0"]).is_err());
        assert!(parse(&["show", "5f1d", "--turns", "0..101"]).is_err());
        assert!(parse(&["list", "--harness", "vim"]).is_err());
        let page = match parse(&["list", "--limit", "101"]) {
            Ok(Command::List { page, .. }) => Some(page),
            _ => None,
        }
        .unwrap();
        assert!(page.page_size(25, 100).is_err());
    }
}
