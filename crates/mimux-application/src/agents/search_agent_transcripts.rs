use jiff::Zoned;
use mimux_models::agents::transcripts::{
    TRANSCRIPT_SEARCH_HITS_PAGE_MAX, TranscriptFilterRequest, TranscriptPageToken,
    TranscriptPageTokenError, TranscriptSearchHit, TranscriptSearchPage, TranscriptSearchQuery,
    TranscriptSearchQueryError, TranscriptTextScope,
};
use thiserror::Error;

use crate::{
    agents::{
        transcript_index_store::{
            TranscriptHitCursor, TranscriptIndexStore, TranscriptTurnKey, TranscriptTurnSearch,
        },
        transcript_query::{
            TranscriptFilterError, TranscriptPagePosition, decode_page_token, encode_page_token,
            name_project, resolve_filter, search_fingerprint,
        },
    },
    ports::app_db::AppDb,
    projects::project_store::ProjectReadStore as _,
};

#[derive(Debug)]
pub struct SearchAgentTranscripts {
    pub filter: TranscriptFilterRequest,
    /// Words and quoted phrases, as [`TranscriptSearchQuery::parse`] reads them.
    pub query: String,
    pub scope: TranscriptTextScope,
    /// At most [`TRANSCRIPT_SEARCH_HITS_PAGE_MAX`], and at least one.
    pub page_size: usize,
    pub page_token: Option<TranscriptPageToken>,
    pub now: Zoned,
}

#[derive(Debug, Error)]
pub enum SearchAgentTranscriptsError {
    #[error(transparent)]
    Query(#[from] TranscriptSearchQueryError),
    #[error(transparent)]
    Filter(#[from] TranscriptFilterError),
    #[error(transparent)]
    PageToken(#[from] TranscriptPageTokenError),
    #[error(transparent)]
    Unexpected(#[from] anyhow::Error),
}

/// Reads a page of the turns whose prompt or final answer matches, latest prompt first, among
/// the sessions the filter names; subagents' turns are not searched.
#[cqrsy::query]
pub async fn execute(
    request: SearchAgentTranscripts,
    store: &impl TranscriptIndexStore,
    db: &impl AppDb,
) -> Result<TranscriptSearchPage, SearchAgentTranscriptsError> {
    let query = TranscriptSearchQuery::parse(&request.query)?;
    let fingerprint = search_fingerprint(&request.filter, &request.query, request.scope);
    let after = request
        .page_token
        .as_ref()
        .map(|token| decode_page_token(fingerprint, token))
        .transpose()?
        .map(|position| TranscriptHitCursor {
            prompt_at: position.at,
            key: TranscriptTurnKey(position.key),
        });
    let projects = db.projects().list(db).await?;
    let filter = resolve_filter(&request.filter, &projects, &request.now)?;
    let limit = request.page_size.clamp(1, TRANSCRIPT_SEARCH_HITS_PAGE_MAX);
    let mut stored = store
        .search_turns(
            TranscriptTurnSearch {
                query: &query,
                scope: request.scope,
                filter: &filter,
            },
            after,
            limit + 1,
        )
        .await?;
    let more = stored.len() > limit;
    stored.truncate(limit);
    let next_page_token = stored.last().filter(|_| more).and_then(|last| {
        encode_page_token(
            fingerprint,
            TranscriptPagePosition {
                at: last.prompt_at,
                key: last.key.0,
            },
        )
    });
    Ok(TranscriptSearchPage {
        hits: stored
            .into_iter()
            .map(|hit| {
                let mut session = hit.session.row;
                name_project(&mut session, &projects);
                TranscriptSearchHit {
                    session,
                    turn: hit.turn,
                    prompt_at: hit.prompt_at,
                    prompt_snippet: hit.prompt_snippet,
                    answer_snippet: hit.answer_snippet,
                }
            })
            .collect(),
        next_page_token,
    })
}
