use std::{path::Path, time::Duration};

use leptos::prelude::*;
use leptos_fetch::{QueryClient, QueryOptions, QueryScopeLocal};
use mimux_client::{MimuxClient, request};
use mimux_models::{ProfileId, ProjectId};
use mimux_wire::v1::{self, GetProfileFileScopeRequest, profile_file_scope};

use crate::{
    entities::profiles::api::query::{ActiveProfileResource, active_profile_id},
    shared::grpc::RequestError,
};

#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::views::files) struct ProfileFileRoot {
    pub(in crate::views::files) project_id: ProjectId,
    pub(in crate::views::files) path: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::views::files) enum ProfileFileScope {
    AllFiles,
    ProjectDirectories { roots: Vec<ProfileFileRoot> },
}

impl ProfileFileScope {
    pub(in crate::views::files) fn project_directories(&self) -> Option<&[ProfileFileRoot]> {
        match self {
            Self::AllFiles => None,
            Self::ProjectDirectories { roots } => Some(roots),
        }
    }

    pub(in crate::views::files) fn root_for_path(&self, path: &str) -> Option<ProfileFileRoot> {
        let path = Path::new(path);
        self.project_directories()?
            .iter()
            .filter(|root| path.starts_with(Path::new(&root.path)))
            .max_by_key(|root| Path::new(&root.path).components().count())
            .cloned()
    }
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
struct ProfileFileScopeQuery {
    profile_id: ProfileId,
    generation: u64,
}

pub(in crate::views::files) type ProfileFileScopeResource =
    LocalResource<Option<Result<ProfileFileScope, RequestError>>>;

fn profile_file_scope_query()
-> QueryScopeLocal<ProfileFileScopeQuery, Result<ProfileFileScope, RequestError>> {
    QueryScopeLocal::new(get_profile_file_scope).with_options(
        QueryOptions::new()
            .with_stale_time(Duration::from_secs(30))
            .with_gc_time(Duration::from_mins(5)),
    )
}

pub(in crate::views::files) fn use_active_profile_file_scope(
    active_profile_resource: ActiveProfileResource,
    generation: RwSignal<u64>,
) -> ProfileFileScopeResource {
    expect_context::<QueryClient>().local_resource(profile_file_scope_query(), move || {
        active_profile_id(active_profile_resource).map(|profile_id| ProfileFileScopeQuery {
            profile_id,
            generation: generation.get(),
        })
    })
}

async fn get_profile_file_scope(
    query: ProfileFileScopeQuery,
) -> Result<ProfileFileScope, RequestError> {
    let scope = expect_context::<MimuxClient>()
        .files()
        .get_profile_file_scope(request(GetProfileFileScopeRequest {
            profile_id: *query.profile_id.as_ref(),
        }))
        .await?
        .into_inner()
        .scope
        .ok_or_else(RequestError::invalid_response)?;
    decode_scope(scope).ok_or(RequestError::InvalidResponse)
}

fn decode_scope(scope: v1::ProfileFileScope) -> Option<ProfileFileScope> {
    match scope.value? {
        profile_file_scope::Value::AllFiles(_) => Some(ProfileFileScope::AllFiles),
        profile_file_scope::Value::ProjectDirectories(project_directories) => {
            Some(ProfileFileScope::ProjectDirectories {
                roots: project_directories
                    .roots
                    .into_iter()
                    .map(|root| {
                        Some(ProfileFileRoot {
                            project_id: ProjectId::try_new(root.project_id).ok()?,
                            path: root.path,
                        })
                    })
                    .collect::<Option<Vec<_>>>()?,
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selects_the_most_specific_project_root_by_path_components() {
        let outer = ProfileFileRoot {
            project_id: ProjectId::try_new("OUT").unwrap(),
            path: "/srv/work".to_string(),
        };
        let nested = ProfileFileRoot {
            project_id: ProjectId::try_new("NEST").unwrap(),
            path: "/srv/work/nested".to_string(),
        };
        let scope = ProfileFileScope::ProjectDirectories {
            roots: vec![outer, nested.clone()],
        };

        assert_eq!(scope.root_for_path("/srv/work/nested/src"), Some(nested));
        assert_eq!(scope.root_for_path("/srv/worktree"), None);
    }
}
