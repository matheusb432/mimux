//! Codecs for the default project scope and the filter that applies it.

use gtl_models::projects::{
    catalogue::ProjectId,
    scope::{ProjectScope, ProjectScopeFilter},
};

use crate::v1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("protobuf message holds an invalid project scope")]
pub struct ProjectScopeCodecError;

#[must_use]
pub fn encode_scope(scope: &ProjectScope) -> v1::ProjectScope {
    v1::ProjectScope {
        project_ids: scope.as_slice().iter().map(ToString::to_string).collect(),
    }
}

pub fn decode_scope(scope: v1::ProjectScope) -> Result<ProjectScope, ProjectScopeCodecError> {
    let ids = scope
        .project_ids
        .into_iter()
        .map(ProjectId::try_new)
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| ProjectScopeCodecError)?;
    ProjectScope::try_new(ids).map_err(|_| ProjectScopeCodecError)
}

#[must_use]
pub const fn encode_scope_filter(filter: ProjectScopeFilter) -> v1::ProjectScopeFilter {
    match filter {
        ProjectScopeFilter::DefaultScope => v1::ProjectScopeFilter::DefaultScope,
        ProjectScopeFilter::DefaultScopeOnly => v1::ProjectScopeFilter::DefaultScopeOnly,
        ProjectScopeFilter::All => v1::ProjectScopeFilter::All,
    }
}

/// Rejects an unspecified or unknown filter, since every project query must choose one.
pub fn decode_scope_filter(value: i32) -> Result<ProjectScopeFilter, ProjectScopeCodecError> {
    match v1::ProjectScopeFilter::try_from(value) {
        Ok(v1::ProjectScopeFilter::DefaultScope) => Ok(ProjectScopeFilter::DefaultScope),
        Ok(v1::ProjectScopeFilter::DefaultScopeOnly) => Ok(ProjectScopeFilter::DefaultScopeOnly),
        Ok(v1::ProjectScopeFilter::All) => Ok(ProjectScopeFilter::All),
        Ok(v1::ProjectScopeFilter::Unspecified) | Err(_) => Err(ProjectScopeCodecError),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scope_filters_round_trip_and_reject_unspecified_values() {
        for filter in [
            ProjectScopeFilter::DefaultScope,
            ProjectScopeFilter::DefaultScopeOnly,
            ProjectScopeFilter::All,
        ] {
            assert_eq!(
                decode_scope_filter(encode_scope_filter(filter) as i32),
                Ok(filter)
            );
        }
        for value in [v1::ProjectScopeFilter::Unspecified as i32, 99] {
            assert_eq!(decode_scope_filter(value), Err(ProjectScopeCodecError));
        }
    }

    #[test]
    fn scopes_round_trip_and_reject_invalid_or_duplicate_ids() {
        let scope = decode_scope(v1::ProjectScope {
            project_ids: vec!["WEB".into(), "API".into()],
        })
        .unwrap();

        assert_eq!(encode_scope(&scope).project_ids, ["API", "WEB"]);
        assert_eq!(
            decode_scope(v1::ProjectScope {
                project_ids: Vec::new()
            })
            .map(|scope| scope.as_slice().len()),
            Ok(0)
        );
        for project_ids in [
            vec!["api".to_owned()],
            vec!["API".to_owned(), "API".to_owned()],
        ] {
            assert_eq!(
                decode_scope(v1::ProjectScope { project_ids }),
                Err(ProjectScopeCodecError)
            );
        }
    }
}
