//! Agent threads on the wire: the rows hosts replicate, the history clients list, and the pages
//! of closed threads.

use mimux_models::{
    SessionName,
    agents::{
        AgentActivityRevision, AgentClosedThreadsCursor, AgentClosedThreadsPage,
        AgentContextTokens, AgentHarness, AgentHostName, AgentHostSync, AgentOwnerEpoch,
        AgentReviewEpoch, AgentStoreIncarnation, AgentSubagentIds, AgentSubagents,
        AgentSyncAnnouncement, AgentSyncCursor, AgentSyncRevision, AgentSyncRow,
        AgentSyncRowContent, AgentSyncRows, AgentTaskId, AgentTaskIds, AgentThread, AgentThreadEnd,
        AgentThreadEndReason, AgentThreadHistory, AgentThreadHost, AgentThreadKey,
        AgentThreadListing, AgentThreadReview, AgentThreadReviewDecision, AgentThreadReviewState,
        AgentThreadVersion, AgentTime, AgentWorkingDirectory,
    },
    terminal_activity::TerminalPaneId,
};
use prost::Message as _;

use super::{
    DecodeModelError,
    agents::{
        ActivityMessage, claude_home, context, conversation, decode_activity, decode_harness,
        encode_activity, optional_text, subagent,
    },
};
use crate::{pb, streaming::FRAME_BYTES_MAX};

/// Bounds the rows one sync response carries, below the stream's frame bound with room for the
/// frame's own fields.
const AGENT_SYNC_ROWS_BYTES_MAX: usize = FRAME_BYTES_MAX - 64 * 1024;
/// Bounds the threads a history or a page of closed threads carries, so a history leaves room
/// for the agents beside it in one stream frame.
const AGENT_THREAD_LISTINGS_BYTES_MAX: usize = FRAME_BYTES_MAX / 2;
/// What a repeated field adds to each element beyond its encoding: its tag and length.
const REPEATED_ELEMENT_OVERHEAD_BYTES: usize = 8;

/// The thread a message names.
pub fn decode_thread_key(
    key: Option<pb::AgentThreadKey>,
) -> Result<AgentThreadKey, DecodeModelError> {
    let key = key.ok_or(DecodeModelError::MissingField("thread"))?;
    Ok(AgentThreadKey {
        harness: decode_harness(key.harness),
        conversation: conversation(key.conversation_id)?,
    })
}

fn decode_agent_host(host: String, field: &'static str) -> Result<AgentHostName, DecodeModelError> {
    AgentHostName::try_new(host).map_err(|_| DecodeModelError::InvalidField(field))
}

fn encode_end_reason(reason: AgentThreadEndReason) -> pb::AgentThreadEndReason {
    match reason {
        AgentThreadEndReason::SessionEnd => pb::AgentThreadEndReason::SessionEnd,
        AgentThreadEndReason::Clear => pb::AgentThreadEndReason::Clear,
        AgentThreadEndReason::PaneClosed => pb::AgentThreadEndReason::PaneClosed,
        AgentThreadEndReason::ShellReturned => pb::AgentThreadEndReason::ShellReturned,
        AgentThreadEndReason::ProcessGone => pb::AgentThreadEndReason::ProcessGone,
        AgentThreadEndReason::Replaced => pb::AgentThreadEndReason::Replaced,
    }
}

/// A reason a later version names reads as a session's end, which closes nothing.
fn decode_end_reason(reason: i32) -> AgentThreadEndReason {
    match pb::AgentThreadEndReason::try_from(reason) {
        Ok(pb::AgentThreadEndReason::Clear) => AgentThreadEndReason::Clear,
        Ok(pb::AgentThreadEndReason::PaneClosed) => AgentThreadEndReason::PaneClosed,
        Ok(pb::AgentThreadEndReason::ShellReturned) => AgentThreadEndReason::ShellReturned,
        Ok(pb::AgentThreadEndReason::ProcessGone) => AgentThreadEndReason::ProcessGone,
        Ok(pb::AgentThreadEndReason::Replaced) => AgentThreadEndReason::Replaced,
        Ok(pb::AgentThreadEndReason::SessionEnd | pb::AgentThreadEndReason::Unspecified)
        | Err(_) => AgentThreadEndReason::SessionEnd,
    }
}

fn subagent_ids(
    ids: Vec<String>,
    field: &'static str,
) -> Result<AgentSubagentIds, DecodeModelError> {
    ids.into_iter()
        .map(|id| subagent(id, field))
        .collect::<Result<Vec<_>, _>>()
        .map(AgentSubagentIds::from_ids)
}

impl From<&AgentThread> for pb::AgentThreadRow {
    fn from(thread: &AgentThread) -> Self {
        use pb::agent_thread_row::Activity;

        let activity = match encode_activity(&thread.activity) {
            ActivityMessage::Working(working) => Activity::Working(working),
            ActivityMessage::Waiting(pending) => Activity::Waiting(pending),
            ActivityMessage::Done(done) => Activity::Done(done),
            ActivityMessage::Errored(failure) => Activity::Errored(failure),
        };
        Self {
            key: Some((&thread.key).into()),
            owner_host: thread.owner.to_string(),
            owner_epoch: thread.version.owner_epoch.get(),
            activity_revision: thread.version.activity_revision.get(),
            session_name: thread.session.as_ref().map(ToString::to_string),
            pane_id: thread.pane.get(),
            working_directory: thread.working_directory.as_ref().map(ToString::to_string),
            claude_home: thread.claude_home.as_ref().map(ToString::to_string),
            title: thread.title.as_ref().map(ToString::to_string),
            task_ids: thread
                .tasks
                .as_slice()
                .iter()
                .map(ToString::to_string)
                .collect(),
            activity: Some(activity),
            turn_started_at_unix_micros: thread.turn_started_at.map(AgentTime::unix_micros),
            activity_changed_at_unix_micros: thread.activity_changed_at.unix_micros(),
            reported_at_unix_micros: thread.reported_at.unix_micros(),
            context_used_percent: thread.context.map(|context| context.percent().into()),
            context_tokens: thread.context_tokens.map(AgentContextTokens::get),
            live_subagent_ids: thread
                .subagents
                .live()
                .iter()
                .map(|id| id.as_ref().to_owned())
                .collect(),
            stopped_subagent_ids: thread
                .subagents
                .stopped()
                .map(|id| id.as_ref().to_owned())
                .collect(),
            subagents_listed_at_unix_micros: thread
                .subagents
                .listed_at()
                .map(AgentTime::unix_micros),
            first_seen_at_unix_micros: thread.first_seen_at.unix_micros(),
            end: thread.ended.map(|end| pb::AgentThreadEnd {
                at_unix_micros: end.at.unix_micros(),
                reason: encode_end_reason(end.reason).into(),
            }),
        }
    }
}

impl TryFrom<pb::AgentThreadRow> for AgentThread {
    type Error = DecodeModelError;

    fn try_from(row: pb::AgentThreadRow) -> Result<Self, Self::Error> {
        use pb::agent_thread_row::Activity;

        let activity = decode_activity(
            match row
                .activity
                .ok_or(DecodeModelError::MissingField("thread.activity"))?
            {
                Activity::Working(working) => ActivityMessage::Working(working),
                Activity::Waiting(pending) => ActivityMessage::Waiting(pending),
                Activity::Done(done) => ActivityMessage::Done(done),
                Activity::Errored(failure) => ActivityMessage::Errored(failure),
            },
        )?;
        let tasks = row
            .task_ids
            .into_iter()
            .map(|id| {
                AgentTaskId::try_new(id)
                    .map_err(|_| DecodeModelError::InvalidField("thread.task_ids"))
            })
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Self {
            key: decode_thread_key(row.key)?,
            owner: decode_agent_host(row.owner_host, "thread.owner_host")?,
            version: AgentThreadVersion {
                owner_epoch: AgentOwnerEpoch::new(row.owner_epoch),
                activity_revision: AgentActivityRevision::new(row.activity_revision),
            },
            session: row
                .session_name
                .map(SessionName::try_new)
                .transpose()
                .map_err(|_| DecodeModelError::InvalidField("thread.session_name"))?,
            pane: TerminalPaneId::new(row.pane_id),
            working_directory: row
                .working_directory
                .map(AgentWorkingDirectory::try_new)
                .transpose()
                .map_err(|_| DecodeModelError::InvalidField("thread.working_directory"))?,
            claude_home: claude_home(row.claude_home, "thread.claude_home")?,
            title: optional_text(row.title, "thread.title")?,
            tasks: AgentTaskIds::try_new(tasks)
                .map_err(|_| DecodeModelError::InvalidField("thread.task_ids"))?,
            activity,
            turn_started_at: row
                .turn_started_at_unix_micros
                .map(AgentTime::from_unix_micros),
            activity_changed_at: AgentTime::from_unix_micros(row.activity_changed_at_unix_micros),
            reported_at: AgentTime::from_unix_micros(row.reported_at_unix_micros),
            context: row.context_used_percent.map(context).transpose()?,
            context_tokens: row.context_tokens.map(AgentContextTokens::new),
            subagents: AgentSubagents::new(
                &subagent_ids(row.live_subagent_ids, "thread.live_subagent_ids")?,
                &subagent_ids(row.stopped_subagent_ids, "thread.stopped_subagent_ids")?,
                row.subagents_listed_at_unix_micros
                    .map(AgentTime::from_unix_micros),
            ),
            first_seen_at: AgentTime::from_unix_micros(row.first_seen_at_unix_micros),
            ended: row.end.map(|end| AgentThreadEnd {
                at: AgentTime::from_unix_micros(end.at_unix_micros),
                reason: decode_end_reason(end.reason),
            }),
        })
    }
}

fn encode_review(key: &AgentThreadKey, review: &AgentThreadReview) -> pb::AgentThreadReviewRow {
    let (decision, version) = match review.decision {
        AgentThreadReviewDecision::Closed(version) => {
            (pb::AgentThreadReviewDecision::Closed, version)
        }
        AgentThreadReviewDecision::Reopened(version) => {
            (pb::AgentThreadReviewDecision::Reopened, version)
        }
    };
    pb::AgentThreadReviewRow {
        key: Some(key.into()),
        author_host: review.author.to_string(),
        review_epoch: review.epoch.get(),
        decision: decision.into(),
        owner_epoch: version.owner_epoch.get(),
        activity_revision: version.activity_revision.get(),
        decided_at_unix_micros: review.decided_at.unix_micros(),
    }
}

fn decode_review(
    row: pb::AgentThreadReviewRow,
) -> Result<(AgentThreadKey, AgentThreadReview), DecodeModelError> {
    let version = AgentThreadVersion {
        owner_epoch: AgentOwnerEpoch::new(row.owner_epoch),
        activity_revision: AgentActivityRevision::new(row.activity_revision),
    };
    let decision = match pb::AgentThreadReviewDecision::try_from(row.decision) {
        Ok(pb::AgentThreadReviewDecision::Closed) => AgentThreadReviewDecision::Closed(version),
        Ok(pb::AgentThreadReviewDecision::Reopened) => AgentThreadReviewDecision::Reopened(version),
        Ok(pb::AgentThreadReviewDecision::Unspecified) | Err(_) => {
            return Err(DecodeModelError::UnknownEnum("review.decision"));
        }
    };
    if row.review_epoch == 0 {
        return Err(DecodeModelError::InvalidField("review.review_epoch"));
    }
    Ok((
        decode_thread_key(row.key)?,
        AgentThreadReview {
            author: decode_agent_host(row.author_host, "review.author_host")?,
            epoch: AgentReviewEpoch::new(row.review_epoch),
            decision,
            decided_at: AgentTime::from_unix_micros(row.decided_at_unix_micros),
        },
    ))
}

impl From<AgentSyncCursor> for pb::AgentSyncCursor {
    fn from(cursor: AgentSyncCursor) -> Self {
        Self {
            incarnation: cursor.incarnation.get(),
            sync_rev: cursor.sync_rev.get(),
        }
    }
}

impl From<pb::AgentSyncCursor> for AgentSyncCursor {
    fn from(cursor: pb::AgentSyncCursor) -> Self {
        Self {
            incarnation: AgentStoreIncarnation::new(cursor.incarnation),
            sync_rev: AgentSyncRevision::new(cursor.sync_rev),
        }
    }
}

impl From<&AgentSyncAnnouncement> for pb::WatchAgentsResponse {
    fn from(announcement: &AgentSyncAnnouncement) -> Self {
        Self {
            sync_announcement: Some(pb::AgentSyncAnnouncement {
                host: announcement.host.to_string(),
                incarnation: announcement.incarnation.get(),
                sync_rev: announcement.sync_rev.get(),
            }),
            ..Self::default()
        }
    }
}

impl TryFrom<pb::AgentSyncAnnouncement> for AgentSyncAnnouncement {
    type Error = DecodeModelError;

    fn try_from(announcement: pb::AgentSyncAnnouncement) -> Result<Self, Self::Error> {
        Ok(Self {
            host: decode_agent_host(announcement.host, "sync_announcement.host")?,
            incarnation: AgentStoreIncarnation::new(announcement.incarnation),
            sync_rev: AgentSyncRevision::new(announcement.sync_rev),
        })
    }
}

fn encode_sync_row(row: &AgentSyncRow) -> pb::AgentSyncRow {
    use pb::agent_sync_row::Row;

    pb::AgentSyncRow {
        sync_rev: row.sync_rev.get(),
        row: Some(match &row.content {
            AgentSyncRowContent::Thread(thread) => Row::Thread(thread.as_ref().into()),
            AgentSyncRowContent::Review { key, review } => Row::Review(encode_review(key, review)),
        }),
    }
}

fn rows_response(rows: Vec<pb::AgentSyncRow>, through: u64) -> pb::WatchAgentsResponse {
    pb::WatchAgentsResponse {
        sync_rows: Some(pb::AgentSyncRows {
            rows,
            through_sync_rev: through,
        }),
        ..pb::WatchAgentsResponse::default()
    }
}

/// The sync responses that carry `rows`, each within the stream's frame bound. Each but the last
/// holds every row through its own last row; the last holds them through the run's revision, and
/// is sent even without rows so an observer's cursor moves past rows that left the host.
#[must_use]
pub fn sync_rows_responses(rows: &AgentSyncRows) -> Vec<pb::WatchAgentsResponse> {
    let mut responses = Vec::new();
    let mut batch = Vec::new();
    let mut batch_bytes = 0;
    for row in rows.rows() {
        let encoded = encode_sync_row(row);
        let bytes = encoded.encoded_len() + REPEATED_ELEMENT_OVERHEAD_BYTES;
        if !batch.is_empty() && batch_bytes + bytes > AGENT_SYNC_ROWS_BYTES_MAX {
            let through = batch
                .last()
                .map_or(0, |row: &pb::AgentSyncRow| row.sync_rev);
            responses.push(rows_response(std::mem::take(&mut batch), through));
            batch_bytes = 0;
        }
        batch_bytes += bytes;
        batch.push(encoded);
    }
    responses.push(rows_response(batch, rows.through().get()));
    responses
}

impl TryFrom<pb::AgentSyncRows> for AgentSyncRows {
    type Error = DecodeModelError;

    fn try_from(rows: pb::AgentSyncRows) -> Result<Self, Self::Error> {
        use pb::agent_sync_row::Row;

        let decoded = rows
            .rows
            .into_iter()
            .map(|row| {
                let content = match row
                    .row
                    .ok_or(DecodeModelError::MissingField("sync_rows.row"))?
                {
                    Row::Thread(thread) => {
                        AgentSyncRowContent::Thread(Box::new(thread.try_into()?))
                    }
                    Row::Review(review) => {
                        let (key, review) = decode_review(review)?;
                        AgentSyncRowContent::Review { key, review }
                    }
                };
                Ok(AgentSyncRow {
                    sync_rev: AgentSyncRevision::new(row.sync_rev),
                    content,
                })
            })
            .collect::<Result<_, DecodeModelError>>()?;
        Self::try_new(decoded, AgentSyncRevision::new(rows.through_sync_rev))
            .map_err(|_| DecodeModelError::InvalidField("sync_rows"))
    }
}

impl From<&AgentThreadListing> for pb::AgentThreadListing {
    fn from(listing: &AgentThreadListing) -> Self {
        use pb::agent_thread_listing::State;

        Self {
            thread: Some((&listing.thread).into()),
            state: Some(match listing.state {
                AgentThreadReviewState::Open => State::Open(pb::AgentThreadOpen {}),
                AgentThreadReviewState::AwaitingReview => {
                    State::AwaitingReview(pb::AgentThreadAwaitingReview {})
                }
                AgentThreadReviewState::Closed { at } => State::Closed(pb::AgentThreadClosed {
                    at_unix_micros: at.unix_micros(),
                }),
            }),
            stale: listing.stale,
        }
    }
}

impl TryFrom<pb::AgentThreadListing> for AgentThreadListing {
    type Error = DecodeModelError;

    fn try_from(listing: pb::AgentThreadListing) -> Result<Self, Self::Error> {
        use pb::agent_thread_listing::State;

        Ok(Self {
            thread: listing
                .thread
                .ok_or(DecodeModelError::MissingField("listing.thread"))?
                .try_into()?,
            state: match listing
                .state
                .ok_or(DecodeModelError::MissingField("listing.state"))?
            {
                State::Open(_) => AgentThreadReviewState::Open,
                State::AwaitingReview(_) => AgentThreadReviewState::AwaitingReview,
                State::Closed(closed) => AgentThreadReviewState::Closed {
                    at: AgentTime::from_unix_micros(closed.at_unix_micros),
                },
            },
            stale: listing.stale,
        })
    }
}

/// Encodes listings in order while they fit `bytes_left`, which they use up.
fn encode_listings(
    listings: &[AgentThreadListing],
    bytes_left: &mut usize,
) -> Vec<pb::AgentThreadListing> {
    let mut encoded = Vec::new();
    for listing in listings {
        let listing: pb::AgentThreadListing = listing.into();
        let bytes = listing.encoded_len() + REPEATED_ELEMENT_OVERHEAD_BYTES;
        if bytes > *bytes_left {
            break;
        }
        *bytes_left -= bytes;
        encoded.push(listing);
    }
    encoded
}

fn encode_host(host: &AgentThreadHost) -> pb::AgentThreadHost {
    use pb::agent_thread_host::Sync;

    pb::AgentThreadHost {
        host: host.host.to_string(),
        closed_unlisted: host.closed_unlisted,
        sync: host.sync.as_ref().map(|sync| match sync {
            AgentHostSync::Pending => Sync::Pending(pb::AgentHostSyncPending {}),
            AgentHostSync::Synced => Sync::Synced(pb::AgentHostSynced {}),
            AgentHostSync::Unreachable(reason) => Sync::Unreachable(reason.clone()),
            AgentHostSync::Unsupported => Sync::Unsupported(pb::AgentHostSyncUnsupported {}),
        }),
    }
}

/// The history as the agents stream carries it, its listings cut where they would outgrow
/// their share of a stream frame, threads not closed first.
impl From<&AgentThreadHistory> for pb::AgentThreads {
    fn from(history: &AgentThreadHistory) -> Self {
        let mut bytes_left = AGENT_THREAD_LISTINGS_BYTES_MAX;
        Self {
            unclosed: encode_listings(&history.unclosed, &mut bytes_left),
            closed: encode_listings(&history.closed, &mut bytes_left),
            hosts: history.hosts.iter().map(encode_host).collect(),
        }
    }
}

impl TryFrom<pb::AgentThreads> for AgentThreadHistory {
    type Error = DecodeModelError;

    fn try_from(threads: pb::AgentThreads) -> Result<Self, Self::Error> {
        use pb::agent_thread_host::Sync;

        let listings = |listings: Vec<pb::AgentThreadListing>| {
            listings
                .into_iter()
                .map(AgentThreadListing::try_from)
                .collect::<Result<Vec<_>, _>>()
        };
        Ok(Self {
            unclosed: listings(threads.unclosed)?,
            closed: listings(threads.closed)?,
            hosts: threads
                .hosts
                .into_iter()
                .map(|host| {
                    Ok(AgentThreadHost {
                        host: decode_agent_host(host.host, "threads.hosts.host")?,
                        closed_unlisted: host.closed_unlisted,
                        sync: host.sync.map(|sync| match sync {
                            Sync::Pending(_) => AgentHostSync::Pending,
                            Sync::Synced(_) => AgentHostSync::Synced,
                            Sync::Unreachable(reason) => AgentHostSync::Unreachable(reason),
                            Sync::Unsupported(_) => AgentHostSync::Unsupported,
                        }),
                    })
                })
                .collect::<Result<_, DecodeModelError>>()?,
        })
    }
}

const PAGE_TOKEN_SEPARATOR: char = '.';

fn encode_page_token(cursor: &AgentClosedThreadsCursor) -> String {
    let harness = match cursor.key.harness {
        AgentHarness::ClaudeCode => "claude",
        AgentHarness::Codex => "codex",
    };
    format!(
        "{}{PAGE_TOKEN_SEPARATOR}{harness}{PAGE_TOKEN_SEPARATOR}{}",
        cursor.closed_at.unix_micros(),
        cursor.key.conversation
    )
}

/// The cursor a `next_page_token` names.
pub fn decode_page_token(token: &str) -> Result<AgentClosedThreadsCursor, DecodeModelError> {
    let invalid = DecodeModelError::InvalidField("page_token");
    let mut parts = token.splitn(3, PAGE_TOKEN_SEPARATOR);
    let (Some(closed_at), Some(harness), Some(conversation_id)) =
        (parts.next(), parts.next(), parts.next())
    else {
        return Err(invalid);
    };
    let harness = match harness {
        "claude" => AgentHarness::ClaudeCode,
        "codex" => AgentHarness::Codex,
        _ => return Err(invalid),
    };
    Ok(AgentClosedThreadsCursor {
        closed_at: AgentTime::from_unix_micros(closed_at.parse().map_err(|_| invalid)?),
        key: AgentThreadKey {
            harness,
            conversation: conversation(conversation_id.to_owned()).map_err(|_| invalid)?,
        },
    })
}

/// The page as a response, cut where it would outgrow a response; a cut page continues after
/// its last listing.
impl From<&AgentClosedThreadsPage> for pb::ListClosedAgentThreadsResponse {
    fn from(page: &AgentClosedThreadsPage) -> Self {
        let mut bytes_left = AGENT_THREAD_LISTINGS_BYTES_MAX;
        let threads = encode_listings(&page.threads, &mut bytes_left);
        let next = if threads.len() < page.threads.len() {
            page.threads[..threads.len()]
                .last()
                .and_then(|last| match last.state {
                    AgentThreadReviewState::Closed { at } => Some(AgentClosedThreadsCursor {
                        closed_at: at,
                        key: last.thread.key.clone(),
                    }),
                    AgentThreadReviewState::Open | AgentThreadReviewState::AwaitingReview => None,
                })
                .or_else(|| page.next.clone())
        } else {
            page.next.clone()
        };
        Self {
            threads,
            next_page_token: next.as_ref().map(encode_page_token).unwrap_or_default(),
        }
    }
}

impl TryFrom<pb::ListClosedAgentThreadsResponse> for AgentClosedThreadsPage {
    type Error = DecodeModelError;

    fn try_from(response: pb::ListClosedAgentThreadsResponse) -> Result<Self, Self::Error> {
        Ok(Self {
            threads: response
                .threads
                .into_iter()
                .map(AgentThreadListing::try_from)
                .collect::<Result<_, _>>()?,
            next: (!response.next_page_token.is_empty())
                .then(|| decode_page_token(&response.next_page_token))
                .transpose()?,
        })
    }
}

#[cfg(test)]
mod tests {
    use mimux_models::agents::{
        AgentActivity, AgentConversationId, AgentFailure, AgentPending, AgentStep, AgentSubagentId,
        AgentText, AgentToolName,
    };

    use super::*;

    fn key(conversation: &str) -> AgentThreadKey {
        AgentThreadKey {
            harness: AgentHarness::Codex,
            conversation: AgentConversationId::try_new(conversation.to_owned()).unwrap(),
        }
    }

    fn host(name: &str) -> AgentHostName {
        AgentHostName::try_new(name.to_owned()).unwrap()
    }

    fn thread(conversation: &str) -> AgentThread {
        let text = |raw: &str| AgentText::try_new(raw.to_owned()).unwrap();
        let id = |raw: &str| AgentSubagentId::try_new(raw.to_owned()).unwrap();
        AgentThread {
            key: key(conversation),
            owner: host("tower"),
            version: AgentThreadVersion {
                owner_epoch: AgentOwnerEpoch::new(2),
                activity_revision: AgentActivityRevision::new(17),
            },
            session: SessionName::try_new("orchard".to_owned()).ok(),
            pane: TerminalPaneId::new(4),
            working_directory: AgentWorkingDirectory::try_new("/work/orchard".to_owned()).ok(),
            claude_home: None,
            title: Some(text("Prune the pears")),
            tasks: AgentTaskIds::try_new(vec![
                AgentTaskId::try_new("MUX-0345".to_owned()).unwrap(),
            ])
            .unwrap(),
            activity: AgentActivity::Waiting(AgentPending::Permission(AgentStep {
                tool: AgentToolName::from_text("Bash").unwrap(),
                summary: Some(text("cargo test")),
            })),
            turn_started_at: Some(AgentTime::from_unix_micros(3)),
            activity_changed_at: AgentTime::from_unix_micros(5),
            reported_at: AgentTime::from_unix_micros(6),
            context: None,
            context_tokens: Some(AgentContextTokens::new(4_000)),
            subagents: AgentSubagents::new(
                &AgentSubagentIds::from_ids([id("survey")]),
                &AgentSubagentIds::from_ids([id("lint")]),
                Some(AgentTime::from_unix_micros(4)),
            ),
            first_seen_at: AgentTime::from_unix_micros(1),
            ended: Some(AgentThreadEnd {
                at: AgentTime::from_unix_micros(9),
                reason: AgentThreadEndReason::ProcessGone,
            }),
        }
    }

    fn review() -> AgentThreadReview {
        AgentThreadReview::write(
            None,
            host("gus"),
            AgentThreadReviewDecision::Reopened(thread("a").version),
            AgentTime::from_unix_micros(10),
        )
    }

    #[test]
    fn rows_round_trip_every_durable_field() {
        let rows = AgentSyncRows::try_new(
            vec![
                AgentSyncRow {
                    sync_rev: AgentSyncRevision::new(3),
                    content: AgentSyncRowContent::Thread(Box::new(thread("a"))),
                },
                AgentSyncRow {
                    sync_rev: AgentSyncRevision::new(4),
                    content: AgentSyncRowContent::Review {
                        key: key("a"),
                        review: review(),
                    },
                },
            ],
            AgentSyncRevision::new(8),
        )
        .unwrap();
        let mut responses = sync_rows_responses(&rows);
        assert_eq!(responses.len(), 1);
        let decoded = AgentSyncRows::try_from(responses.remove(0).sync_rows.unwrap()).unwrap();
        assert_eq!(decoded, rows);

        let mut errored = thread("b");
        errored.activity = AgentActivity::Errored(AgentFailure {
            kind: AgentText::try_new("rate_limit".to_owned()).unwrap(),
            message: None,
        });
        errored.ended = None;
        let row = pb::AgentThreadRow::from(&errored);
        assert_eq!(AgentThread::try_from(row), Ok(errored));
    }

    #[test]
    fn large_runs_split_into_frames_that_each_hold_every_row_through_their_last() {
        let mut big = thread("a");
        big.working_directory =
            AgentWorkingDirectory::try_new(format!("/{}", "w".repeat(4000))).ok();
        let rows: Vec<_> = (1..=400)
            .map(|sync_rev| AgentSyncRow {
                sync_rev: AgentSyncRevision::new(sync_rev),
                content: AgentSyncRowContent::Thread(Box::new(big.clone())),
            })
            .collect();
        let rows = AgentSyncRows::try_new(rows, AgentSyncRevision::new(500)).unwrap();
        let responses = sync_rows_responses(&rows);
        assert!(responses.len() > 1);
        let mut next = 1;
        for response in &responses {
            assert!(response.encoded_len() <= FRAME_BYTES_MAX);
            let frame = response.sync_rows.as_ref().unwrap();
            assert_eq!(frame.rows.first().map(|row| row.sync_rev), Some(next));
            next = frame.rows.last().unwrap().sync_rev + 1;
            if next <= 400 {
                assert_eq!(frame.through_sync_rev, next - 1);
            }
        }
        assert_eq!(next, 401);
        assert_eq!(
            responses
                .last()
                .unwrap()
                .sync_rows
                .as_ref()
                .unwrap()
                .through_sync_rev,
            500
        );
        let empty = sync_rows_responses(&AgentSyncRows::default());
        assert_eq!(empty.len(), 1);
    }

    #[test]
    fn page_tokens_name_the_last_closed_thread_and_refuse_others() {
        let cursor = AgentClosedThreadsCursor {
            closed_at: AgentTime::from_unix_micros(-42),
            key: key("conv_1-a"),
        };
        assert_eq!(decode_page_token(&encode_page_token(&cursor)), Ok(cursor));
        for token in [
            "",
            "12",
            "12.codex",
            "x.codex.a",
            "12.vim.a",
            "12.codex.a b",
        ] {
            assert!(decode_page_token(token).is_err(), "{token}");
        }
    }

    #[test]
    fn a_page_cut_to_fit_continues_after_its_last_listing() {
        let mut big = thread("a");
        big.working_directory =
            AgentWorkingDirectory::try_new(format!("/{}", "w".repeat(4000))).ok();
        let listings: Vec<_> = (0..200)
            .map(|index| {
                let mut thread = big.clone();
                thread.key = key(&format!("t{index}"));
                AgentThreadListing {
                    thread,
                    state: AgentThreadReviewState::Closed {
                        at: AgentTime::from_unix_micros(1000 - index),
                    },
                    stale: false,
                }
            })
            .collect();
        let page = AgentClosedThreadsPage {
            threads: listings,
            next: None,
        };
        let response = pb::ListClosedAgentThreadsResponse::from(&page);
        assert!(response.threads.len() < 200);
        let decoded = AgentClosedThreadsPage::try_from(response).unwrap();
        let last = decoded.threads.last().unwrap();
        assert_eq!(decoded.next.unwrap().key, last.thread.key);
    }
}
