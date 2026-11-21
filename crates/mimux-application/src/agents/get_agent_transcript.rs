use mimux_models::agents::transcripts::{
    TRANSCRIPT_SUBAGENTS_SHOWN_MAX, TRANSCRIPT_TEXT_CHARS_SHOWN_MAX, TRANSCRIPT_TURNS_SHOWN_MAX,
    TranscriptSessionDetail, TranscriptSessionId, TranscriptSessionIdPrefix, TranscriptTurn,
    TranscriptTurnIndex,
};
use thiserror::Error;

use crate::{
    agents::{transcript_index_store::TranscriptIndexStore, transcript_query::name_project},
    ports::app_db::AppDb,
    projects::project_store::ProjectReadStore as _,
};

/// Bounds the sessions an ambiguous prefix names.
const TRANSCRIPT_PREFIX_MATCHES_MAX: usize = 8;

#[derive(Debug)]
pub struct GetAgentTranscript {
    pub id: TranscriptSessionIdPrefix,
    pub turns_from: TranscriptTurnIndex,
    /// At most [`TRANSCRIPT_TURNS_SHOWN_MAX`].
    pub turns_max: u32,
    /// Cuts each prompt and answer to this many characters, at most
    /// [`TRANSCRIPT_TEXT_CHARS_SHOWN_MAX`].
    pub text_chars_max: u32,
}

#[derive(Debug, Error)]
pub enum GetAgentTranscriptError {
    #[error("no indexed session's ID starts with {0}")]
    NotFound(TranscriptSessionIdPrefix),
    #[error("{prefix} starts the IDs of several sessions, such as {}", .sessions.iter().map(ToString::to_string).collect::<Vec<_>>().join(", "))]
    Ambiguous {
        prefix: TranscriptSessionIdPrefix,
        sessions: Vec<TranscriptSessionId>,
    },
    #[error(transparent)]
    Unexpected(#[from] anyhow::Error),
}

/// Reads the one session whose ID starts with the prefix, a range of its turns with each text
/// cut to the requested length, and the subagents it started. A session indexed from several
/// files reads as its latest.
#[cqrsy::query]
pub async fn execute(
    query: GetAgentTranscript,
    store: &impl TranscriptIndexStore,
    db: &impl AppDb,
) -> Result<TranscriptSessionDetail, GetAgentTranscriptError> {
    let matches = store
        .sessions_with_id_prefix(&query.id, TRANSCRIPT_PREFIX_MATCHES_MAX)
        .await?;
    let mut sessions: Vec<TranscriptSessionId> = Vec::new();
    for stored in &matches {
        if !sessions.contains(&stored.row.id) {
            sessions.push(stored.row.id.clone());
        }
    }
    if sessions.len() > 1 {
        return Err(GetAgentTranscriptError::Ambiguous {
            prefix: query.id,
            sessions,
        });
    }
    let Some(stored) = matches.into_iter().next() else {
        return Err(GetAgentTranscriptError::NotFound(query.id));
    };
    let projects = db.projects().list(db).await?;
    let turns = store
        .session_turns(
            stored.key,
            query.turns_from,
            query.turns_max.min(TRANSCRIPT_TURNS_SHOWN_MAX),
        )
        .await?;
    let subagents = store
        .subagents(
            &stored.row.id,
            stored.row.account.harness,
            TRANSCRIPT_SUBAGENTS_SHOWN_MAX,
        )
        .await?;
    let mut session = stored.row;
    name_project(&mut session, &projects);
    let chars_max = query.text_chars_max.min(TRANSCRIPT_TEXT_CHARS_SHOWN_MAX);
    Ok(TranscriptSessionDetail {
        session,
        turns: turns
            .into_iter()
            .map(|turn| cut_turn(turn, usize::try_from(chars_max).unwrap_or(usize::MAX)))
            .collect(),
        subagents,
    })
}

fn cut_turn(turn: TranscriptTurn, chars_max: usize) -> TranscriptTurn {
    TranscriptTurn {
        prompt: turn.prompt.truncated_to_chars(chars_max),
        answer: turn
            .answer
            .map(|answer| answer.truncated_to_chars(chars_max)),
        answer_message_id: None,
        ..turn
    }
}
