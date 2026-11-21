//! What transcript queries share: the filter a request names, as the index reads it, the
//! project each session belongs to, and page tokens bound to a request's filter and order.

use jiff::{Timestamp, Zoned};
use mimux_models::{
    Project,
    agents::{
        AgentHarness,
        transcripts::{
            TranscriptFilterRequest, TranscriptPageToken, TranscriptPageTokenError,
            TranscriptProject, TranscriptSessionRow, TranscriptTextScope, TranscriptTimeRange,
            TranscriptTimeRangeError, project_for_cwd,
        },
    },
};
use thiserror::Error;

use crate::agents::transcript_index_store::TranscriptSessionFilter;

#[derive(Debug, Error)]
pub enum TranscriptFilterError {
    #[error("no registered project has the ID or name {0:?}")]
    UnknownProject(String),
    #[error(transparent)]
    TimeRange(#[from] TranscriptTimeRangeError),
}

/// The filter the index reads, with the project resolved among `projects` by ID, else by name
/// ignoring case, and times read against `now`.
pub fn resolve_filter(
    request: &TranscriptFilterRequest,
    projects: &[Project],
    now: &Zoned,
) -> Result<TranscriptSessionFilter, TranscriptFilterError> {
    let project_path = request
        .project
        .as_ref()
        .map(|wanted| {
            project_named(projects, wanted)
                .map(|project| project.path().clone())
                .ok_or_else(|| TranscriptFilterError::UnknownProject(wanted.clone()))
        })
        .transpose()?;
    Ok(TranscriptSessionFilter {
        project_path,
        account: request.account.clone(),
        harness: request.harness,
        time_range: TranscriptTimeRange::parse(
            request.since.as_deref(),
            request.until.as_deref(),
            now,
        )?,
    })
}

/// What tells this request's results apart from another's, so a page token works only for
/// the request that issued it. Times are kept as written, so a relative range's next page
/// still continues it.
fn fingerprint(request: &TranscriptFilterRequest, extra: &[&str]) -> u64 {
    let harness = match request.harness {
        None => "",
        Some(AgentHarness::ClaudeCode) => "claude",
        Some(AgentHarness::Codex) => "codex",
    };
    let fields = [
        request.project.as_deref().unwrap_or_default(),
        request.account.as_ref().map_or("", AsRef::as_ref),
        harness,
        request.since.as_deref().unwrap_or_default(),
        request.until.as_deref().unwrap_or_default(),
    ];
    fields
        .iter()
        .chain(extra)
        .fold(FNV_OFFSET_BASIS, |hash, field| {
            fnv1a(fnv1a(hash, field.as_bytes()), &[0])
        })
}

pub(crate) fn sessions_fingerprint(request: &TranscriptFilterRequest) -> u64 {
    fingerprint(request, &["sessions"])
}

pub(crate) fn search_fingerprint(
    request: &TranscriptFilterRequest,
    query: &str,
    scope: TranscriptTextScope,
) -> u64 {
    let scope = match scope {
        TranscriptTextScope::Prompts => "prompts",
        TranscriptTextScope::Answers => "answers",
        TranscriptTextScope::PromptsAndAnswers => "both",
    };
    fingerprint(request, &["search", query, scope])
}

fn project_named<'p>(projects: &'p [Project], wanted: &str) -> Option<&'p Project> {
    let by_name = |project: &&Project| project.display_name().as_ref().eq_ignore_ascii_case(wanted);
    projects
        .iter()
        .find(|project| project.id().as_ref() == wanted)
        .or_else(|| projects.iter().find(by_name))
}

const FNV_OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
const FNV_PRIME: u64 = 0x0100_0000_01b3;

fn fnv1a(hash: u64, bytes: &[u8]) -> u64 {
    bytes.iter().fold(hash, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(FNV_PRIME)
    })
}

/// Where a page continues: after the row at this instant with this key, in descending order.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct TranscriptPagePosition {
    pub(crate) at: Timestamp,
    pub(crate) key: i64,
}

const PAGE_TOKEN_VERSION: &str = "t1";
const PAGE_TOKEN_SEPARATOR: char = '.';

pub(crate) fn encode_page_token(
    fingerprint: u64,
    position: TranscriptPagePosition,
) -> Option<TranscriptPageToken> {
    let token = format!(
        "{PAGE_TOKEN_VERSION}{PAGE_TOKEN_SEPARATOR}{fingerprint:016x}{PAGE_TOKEN_SEPARATOR}{}{PAGE_TOKEN_SEPARATOR}{}",
        position.at.as_microsecond(),
        position.key
    );
    TranscriptPageToken::try_new(token).ok()
}

pub(crate) fn decode_page_token(
    fingerprint: u64,
    token: &TranscriptPageToken,
) -> Result<TranscriptPagePosition, TranscriptPageTokenError> {
    let mut parts = token.as_ref().split(PAGE_TOKEN_SEPARATOR);
    let (Some(PAGE_TOKEN_VERSION), Some(issued_for), Some(at), Some(key), None) = (
        parts.next(),
        parts.next(),
        parts.next(),
        parts.next(),
        parts.next(),
    ) else {
        return Err(TranscriptPageTokenError);
    };
    if u64::from_str_radix(issued_for, 16) != Ok(fingerprint) {
        return Err(TranscriptPageTokenError);
    }
    let at = at
        .parse()
        .ok()
        .and_then(|micros| Timestamp::from_microsecond(micros).ok())
        .ok_or(TranscriptPageTokenError)?;
    let key = key.parse().map_err(|_| TranscriptPageTokenError)?;
    Ok(TranscriptPagePosition { at, key })
}

/// Names the project a session belongs to: the longest registered path its working directory
/// matches.
pub(crate) fn name_project(row: &mut TranscriptSessionRow, projects: &[Project]) {
    row.project = row
        .cwd
        .as_ref()
        .and_then(|cwd| {
            project_for_cwd(cwd.as_ref(), projects, |project| {
                project.path().as_path().to_str().unwrap_or_default()
            })
        })
        .map(|project| TranscriptProject {
            id: project.id().clone(),
            name: project.display_name().clone(),
        });
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "test setup and assertions")]
mod tests {
    use super::*;

    fn request(since: &str) -> TranscriptFilterRequest {
        TranscriptFilterRequest {
            project: Some("mimux".to_owned()),
            since: Some(since.to_owned()),
            ..TranscriptFilterRequest::default()
        }
    }

    #[test]
    fn page_tokens_round_trip_for_the_request_that_issued_them_only() {
        let position = TranscriptPagePosition {
            at: Timestamp::from_microsecond(1_700_000_000_123_456).unwrap(),
            key: 42,
        };
        let issued = sessions_fingerprint(&request("24h"));
        let token = encode_page_token(issued, position).unwrap();
        assert_eq!(decode_page_token(issued, &token), Ok(position));
        for other in [
            sessions_fingerprint(&request("7d")),
            search_fingerprint(
                &request("24h"),
                "bug",
                TranscriptTextScope::PromptsAndAnswers,
            ),
        ] {
            assert_eq!(
                decode_page_token(other, &token),
                Err(TranscriptPageTokenError)
            );
        }
        assert_ne!(
            search_fingerprint(&request("24h"), "bug", TranscriptTextScope::Prompts),
            search_fingerprint(&request("24h"), "bug", TranscriptTextScope::Answers)
        );
    }

    #[test]
    fn foreign_or_mangled_tokens_are_refused() {
        let issued = sessions_fingerprint(&request("24h"));
        for token in [
            "t1.zz.1.2",
            "t2.0.1.2",
            "t1.0.1",
            &format!("t1.{issued:016x}.x.2"),
            &format!("t1.{issued:016x}.1.2.3"),
        ] {
            let token = TranscriptPageToken::try_new(token.to_owned()).unwrap();
            assert!(decode_page_token(issued, &token).is_err(), "{token}");
        }
    }
}
