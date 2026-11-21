use jiff::Zoned;
use mimux_models::agents::transcripts::{
    TRANSCRIPT_SESSIONS_PAGE_MAX, TranscriptFilterRequest, TranscriptPageToken,
    TranscriptPageTokenError, TranscriptSessionsPage,
};
use thiserror::Error;

use crate::{
    agents::{
        transcript_index_store::{
            TranscriptIndexStore, TranscriptSessionCursor, TranscriptSessionKey,
        },
        transcript_query::{
            TranscriptFilterError, TranscriptPagePosition, decode_page_token, encode_page_token,
            name_project, resolve_filter, sessions_fingerprint,
        },
    },
    ports::app_db::AppDb,
    projects::project_store::ProjectReadStore as _,
};

#[derive(Debug)]
pub struct ListAgentTranscripts {
    pub filter: TranscriptFilterRequest,
    /// At most [`TRANSCRIPT_SESSIONS_PAGE_MAX`], and at least one.
    pub page_size: usize,
    pub page_token: Option<TranscriptPageToken>,
    pub now: Zoned,
}

#[derive(Debug, Error)]
pub enum ListAgentTranscriptsError {
    #[error(transparent)]
    Filter(#[from] TranscriptFilterError),
    #[error(transparent)]
    PageToken(#[from] TranscriptPageTokenError),
    #[error(transparent)]
    Unexpected(#[from] anyhow::Error),
}

/// Reads a page of indexed sessions, latest activity first, each named by the project it
/// belongs to. A page continues after the last session of the one before it.
#[cqrsy::query]
pub async fn execute(
    query: ListAgentTranscripts,
    store: &impl TranscriptIndexStore,
    db: &impl AppDb,
) -> Result<TranscriptSessionsPage, ListAgentTranscriptsError> {
    let fingerprint = sessions_fingerprint(&query.filter);
    let after = query
        .page_token
        .as_ref()
        .map(|token| decode_page_token(fingerprint, token))
        .transpose()?
        .map(|position| TranscriptSessionCursor {
            last_at: position.at,
            key: TranscriptSessionKey(position.key),
        });
    let projects = db.projects().list(db).await?;
    let filter = resolve_filter(&query.filter, &projects, &query.now)?;
    let limit = query.page_size.clamp(1, TRANSCRIPT_SESSIONS_PAGE_MAX);
    let mut stored = store.sessions(&filter, after, limit + 1).await?;
    let more = stored.len() > limit;
    stored.truncate(limit);
    let next_page_token = stored
        .last()
        .filter(|_| more)
        .and_then(|last| {
            last.row.last_at.map(|at| TranscriptPagePosition {
                at,
                key: last.key.0,
            })
        })
        .and_then(|position| encode_page_token(fingerprint, position));
    Ok(TranscriptSessionsPage {
        sessions: stored
            .into_iter()
            .map(|mut stored| {
                name_project(&mut stored.row, &projects);
                stored.row
            })
            .collect(),
        next_page_token,
    })
}
