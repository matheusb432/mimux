//! Agent threads from the command line: close and reopen them, sync the configured hosts, and
//! list the threads not closed and the closed history with the commands that resume them.

use std::{fmt::Write as _, time::Duration};

use clap::Args;
use mimux_client::{MimuxClient, request};
use mimux_models::{
    agents::{
        AGENT_CLOSED_THREADS_PAGE_MAX, AgentClosedThreadsPage, AgentConversationId, AgentHarness,
        AgentHostSync, AgentThread, AgentThreadHistory, AgentThreadKey, AgentThreadListing,
        AgentThreadReviewState, AgentTime,
    },
    connections::ConfiguredServerPort,
};
use mimux_wire::pb;

use crate::{error::Error, output::Outcome, rpc};

/// Bounds the wait for the agents stream's first response.
const THREADS_READ_DURATION_MAX: Duration = Duration::from_secs(15);

/// A thread by its harness and conversation.
#[derive(Debug, Args)]
pub(super) struct ThreadArguments {
    /// The thread's harness: `claude` or `codex`.
    #[arg(value_parser = parse_harness)]
    harness: AgentHarness,
    /// The thread's conversation ID, as `claude --resume` or `codex resume` takes it.
    #[arg(value_parser = super::parse_conversation)]
    conversation: AgentConversationId,
}

impl ThreadArguments {
    fn key(self) -> pb::AgentThreadKey {
        pb::AgentThreadKey::from(&AgentThreadKey {
            harness: self.harness,
            conversation: self.conversation,
        })
    }
}

#[derive(Debug, Args)]
pub(super) struct HistoryArguments {
    /// Continue after the page that printed this cursor.
    #[arg(long)]
    before: Option<String>,
    /// How many closed threads to list, at most 50.
    #[arg(long, default_value_t = 25, value_parser = parse_limit)]
    limit: u32,
}

fn parse_limit(value: &str) -> Result<u32, String> {
    let limit: u32 = value
        .parse()
        .map_err(|_| "the limit is a count".to_owned())?;
    let fits = usize::try_from(limit)
        .is_ok_and(|limit| (1..=AGENT_CLOSED_THREADS_PAGE_MAX).contains(&limit));
    if fits {
        Ok(limit)
    } else {
        Err(format!("the limit is 1 to {AGENT_CLOSED_THREADS_PAGE_MAX}"))
    }
}

fn parse_harness(value: &str) -> Result<AgentHarness, String> {
    match value {
        "claude" | "claude-code" => Ok(AgentHarness::ClaudeCode),
        "codex" => Ok(AgentHarness::Codex),
        _ => Err("the harness is `claude` or `codex`".to_owned()),
    }
}

const fn harness_name(harness: AgentHarness) -> &'static str {
    match harness {
        AgentHarness::ClaudeCode => "claude",
        AgentHarness::Codex => "codex",
    }
}

pub(super) async fn close(
    port: ConfiguredServerPort,
    thread: ThreadArguments,
) -> Result<Outcome, Error> {
    let client = rpc::connect(port).await?;
    client
        .agents()
        .close_agent_thread(request(pb::CloseAgentThreadRequest {
            thread: Some(thread.key()),
        }))
        .await
        .map_err(|status| rpc::error(&status))?;
    Ok(super::silent())
}

pub(super) async fn reopen(
    port: ConfiguredServerPort,
    thread: ThreadArguments,
) -> Result<Outcome, Error> {
    let client = rpc::connect(port).await?;
    client
        .agents()
        .reopen_agent_thread(request(pb::ReopenAgentThreadRequest {
            thread: Some(thread.key()),
        }))
        .await
        .map_err(|status| rpc::error(&status))?;
    Ok(super::silent())
}

pub(super) async fn sync(port: ConfiguredServerPort) -> Result<Outcome, Error> {
    let client = rpc::connect(port).await?;
    client
        .agents()
        .sync_agent_hosts(request(pb::SyncAgentHostsRequest {}))
        .await
        .map_err(|status| rpc::error(&status))?;
    Ok(super::silent())
}

pub(super) async fn history(
    port: ConfiguredServerPort,
    arguments: HistoryArguments,
) -> Result<Outcome, Error> {
    let client = rpc::connect(port).await?;
    let response = client
        .agents()
        .list_closed_agent_threads(request(pb::ListClosedAgentThreadsRequest {
            page_size: arguments.limit,
            page_token: arguments.before,
        }))
        .await
        .map_err(|status| rpc::error(&status))?
        .into_inner();
    let token = response.next_page_token.clone();
    let page = AgentClosedThreadsPage::try_from(response)
        .map_err(|error| Error::Unexpected(format!("Mimux sent an invalid page: {error}")))?;
    Ok(Outcome::success(history_text(&page, &token)))
}

/// Lists the threads not closed and each host's replication, from the agents stream's first
/// response.
pub(super) async fn threads(port: ConfiguredServerPort) -> Result<Outcome, Error> {
    let client = rpc::connect(port).await?;
    let history = read_history(&client, port).await?;
    Ok(Outcome::success(threads_text(&history)))
}

async fn read_history(
    client: &MimuxClient,
    port: ConfiguredServerPort,
) -> Result<AgentThreadHistory, Error> {
    let bootstrap = client
        .connections()
        .open_stream_connection(request(pb::OpenStreamConnectionRequest {}))
        .await
        .map_err(|status| rpc::error(&status))?
        .into_inner();
    let unavailable =
        |error: mimux_client::streaming::StreamError| Error::Unavailable(error.to_string());
    let connection = mimux_client::streaming::StreamConnection::connect(
        bootstrap,
        &format!("http://127.0.0.1:{port}"),
    )
    .await
    .map_err(unavailable)?;
    let response = async {
        // This machine's agents only, so reading the threads observes no host's live agents.
        let mut stream = connection
            .open(pb::stream_open::Request::Agents(pb::WatchAgentsRequest {
                local_only: true,
                threads: true,
                ..pb::WatchAgentsRequest::default()
            }))
            .await
            .map_err(unavailable)?;
        tokio::time::timeout(
            THREADS_READ_DURATION_MAX,
            stream.message::<pb::WatchAgentsResponse>(),
        )
        .await
        .map_err(|_| Error::Unavailable("the agent threads did not arrive in time".to_owned()))?
        .map_err(unavailable)?
        .ok_or_else(|| Error::Unexpected("the agents stream closed without threads".to_owned()))
    }
    .await;
    connection.close().await;
    let threads = response?
        .threads
        .ok_or_else(|| Error::Unexpected("Mimux omitted the agent threads".to_owned()))?;
    AgentThreadHistory::try_from(threads)
        .map_err(|error| Error::Unexpected(format!("Mimux sent invalid threads: {error}")))
}

fn time_text(at: AgentTime) -> String {
    jiff::Timestamp::from_microsecond(at.unix_micros()).map_or_else(
        |_| at.unix_micros().to_string(),
        |timestamp| timestamp.strftime("%Y-%m-%d %H:%M UTC").to_string(),
    )
}

/// Quotes `word` for a POSIX shell when it needs quoting.
fn shell_word(word: &str) -> String {
    let plain = !word.is_empty()
        && word
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"/._-+=:,@%".contains(&byte));
    if plain {
        word.to_owned()
    } else {
        format!("'{}'", word.replace('\'', r"'\''"))
    }
}

/// The command that resumes `thread` in its directory.
fn resume_command(thread: &AgentThread) -> String {
    let conversation = thread.key.conversation.as_ref();
    let resume = match thread.key.harness {
        AgentHarness::ClaudeCode => {
            let home = thread
                .claude_home
                .as_ref()
                .map_or_else(String::new, |home| {
                    format!("CLAUDE_CONFIG_DIR={} ", shell_word(home.as_ref()))
                });
            format!("{home}claude --resume {conversation}")
        }
        AgentHarness::Codex => format!("codex resume {conversation}"),
    };
    match &thread.working_directory {
        Some(directory) => format!("cd {} && {resume}", shell_word(directory.as_ref())),
        None => resume,
    }
}

fn listing_text(listing: &AgentThreadListing, text: &mut String) {
    let thread = &listing.thread;
    let state = match listing.state {
        AgentThreadReviewState::Open => "open".to_owned(),
        AgentThreadReviewState::AwaitingReview => "awaiting review".to_owned(),
        AgentThreadReviewState::Closed { at } => format!("closed {}", time_text(at)),
    };
    let staleness = if listing.stale { " (stale)" } else { "" };
    let _ = writeln!(
        text,
        "{}  {} {}  {state}{staleness}",
        thread.owner,
        harness_name(thread.key.harness),
        thread.key.conversation,
    );
    if let Some(title) = &thread.title {
        let _ = writeln!(text, "    {title}");
    }
    let _ = writeln!(
        text,
        "    last active {}",
        time_text(thread.last_activity_at())
    );
    if let Some(directory) = &thread.working_directory {
        let _ = writeln!(text, "    cwd: {directory}");
    }
    let _ = writeln!(text, "    resume: {}", resume_command(thread));
}

fn history_text(page: &AgentClosedThreadsPage, token: &str) -> String {
    let mut text = String::new();
    if page.threads.is_empty() {
        text.push_str("no closed threads\n");
    }
    for listing in &page.threads {
        listing_text(listing, &mut text);
    }
    if !token.is_empty() {
        let _ = writeln!(text, "more: mimux agents history --before {token}");
    }
    text
}

fn threads_text(history: &AgentThreadHistory) -> String {
    let mut text = String::new();
    for host in &history.hosts {
        let sync = match &host.sync {
            None => "this machine".to_owned(),
            Some(AgentHostSync::Pending) => "not reached yet".to_owned(),
            Some(AgentHostSync::Synced) => "synced".to_owned(),
            Some(AgentHostSync::Unreachable(reason)) => format!("unreachable: {reason}"),
            Some(AgentHostSync::Unsupported) => "its Mimux cannot sync threads".to_owned(),
        };
        let closed = history
            .closed
            .iter()
            .filter(|listing| listing.thread.owner == host.host)
            .count();
        let older = if host.closed_unlisted {
            ", older ones in `mimux agents history`"
        } else {
            ""
        };
        let _ = writeln!(
            text,
            "{}: {sync}, {closed} recently closed{older}",
            host.host
        );
    }
    if history.unclosed.is_empty() {
        text.push_str("\nno threads open or awaiting review\n");
    }
    for listing in &history.unclosed {
        text.push('\n');
        listing_text(listing, &mut text);
        let thread = &listing.thread.key;
        if listing.state == AgentThreadReviewState::AwaitingReview {
            let _ = writeln!(
                text,
                "    close: mimux agents close {} {}",
                harness_name(thread.harness),
                thread.conversation
            );
        }
    }
    text
}

#[cfg(test)]
mod tests {
    use mimux_models::{
        agents::{
            AgentActivity, AgentOwnerEpoch, AgentSubagents, AgentTaskIds, AgentThreadVersion,
            AgentWorkingDirectory, ClaudeHome,
        },
        terminal_activity::TerminalPaneId,
    };

    use super::*;

    fn thread(harness: AgentHarness) -> AgentThread {
        AgentThread {
            key: AgentThreadKey {
                harness,
                conversation: AgentConversationId::try_new("c-1".to_owned()).unwrap(),
            },
            owner: mimux_models::agents::AgentHostName::try_new("tower".to_owned()).unwrap(),
            version: AgentThreadVersion {
                owner_epoch: AgentOwnerEpoch::new(0),
                ..AgentThreadVersion::default()
            },
            session: None,
            pane: TerminalPaneId::new(1),
            working_directory: AgentWorkingDirectory::try_new("/work/my orchard".to_owned()).ok(),
            claude_home: None,
            title: None,
            tasks: AgentTaskIds::default(),
            activity: AgentActivity::Done(None),
            turn_started_at: None,
            activity_changed_at: AgentTime::from_unix_micros(0),
            reported_at: AgentTime::from_unix_micros(0),
            context: None,
            context_tokens: None,
            subagents: AgentSubagents::default(),
            first_seen_at: AgentTime::from_unix_micros(0),
            ended: None,
        }
    }

    #[test]
    fn resume_commands_return_to_the_threads_directory_and_home() {
        let mut claude = thread(AgentHarness::ClaudeCode);
        assert_eq!(
            resume_command(&claude),
            "cd '/work/my orchard' && claude --resume c-1"
        );
        claude.working_directory = None;
        claude.claude_home = ClaudeHome::try_new("/home/ana/.claude-work".to_owned()).ok();
        assert_eq!(
            resume_command(&claude),
            "CLAUDE_CONFIG_DIR=/home/ana/.claude-work claude --resume c-1"
        );
        assert_eq!(
            resume_command(&thread(AgentHarness::Codex)),
            "cd '/work/my orchard' && codex resume c-1"
        );
        assert_eq!(
            time_text(AgentTime::from_unix_micros(0)),
            "1970-01-01 00:00 UTC"
        );
    }

    #[test]
    fn threads_are_named_by_harness_and_conversation() {
        assert_eq!(parse_harness("claude"), Ok(AgentHarness::ClaudeCode));
        assert_eq!(parse_harness("codex"), Ok(AgentHarness::Codex));
        assert!(parse_harness("vim").is_err());
        assert_eq!(parse_limit("50"), Ok(50));
        assert!(parse_limit("0").is_err() && parse_limit("51").is_err());
    }
}
