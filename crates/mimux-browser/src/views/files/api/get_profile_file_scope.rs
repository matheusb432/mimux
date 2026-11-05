use std::time::Duration;

use leptos::prelude::*;
use leptos_fetch::{QueryClient, QueryOptions, QueryScopeLocal};
use mimux_client::{MimuxClient, request};
use mimux_models::{ProfileId, ProjectId};
use mimux_wire::pb::{self, GetProfileFileScopeRequest, profile_file_scope};

use crate::{
    shared::grpc::RequestError,
    views::profiles::api::query::{ActiveProfileMemo, active_profile_id, use_get_active_profile},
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
            .with_gc_time(Duration::from_mins(30))
            // Catalog changes reload them, on a timer while their stream is down.
            .with_stale_time(Duration::from_mins(30)),
    )
}

pub(in crate::views::files) fn use_active_profile_file_scope(
    active_profile_resource: ActiveProfileMemo,
    generation: RwSignal<u64>,
) -> ProfileFileScopeResource {
    expect_context::<QueryClient>().local_resource(profile_file_scope_query(), move || {
        active_profile_file_scope_query(active_profile_resource, generation)
    })
}

fn active_profile_file_scope_query(
    active_profile_resource: ActiveProfileMemo,
    generation: RwSignal<u64>,
) -> Option<ProfileFileScopeQuery> {
    active_profile_id(active_profile_resource).map(|profile_id| ProfileFileScopeQuery {
        profile_id,
        generation: generation.get(),
    })
}

pub(in crate::views::files) fn preload_active_profile_file_scope(generation: RwSignal<u64>) {
    let _ = use_active_profile_file_scope(use_get_active_profile(), generation);
}

pub(crate) fn invalidate_profile_file_scope(query_client: QueryClient) {
    query_client.invalidate_query_scope(profile_file_scope_query());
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

pub(in crate::views::files) fn use_profile_scope_fetching(
    active_profile_resource: ActiveProfileMemo,
    generation: RwSignal<u64>,
) -> Signal<bool> {
    expect_context::<QueryClient>()
        .subscribe_is_fetching_local(profile_file_scope_query(), move || {
            active_profile_file_scope_query(active_profile_resource, generation)
        })
}

fn decode_scope(scope: pb::ProfileFileScope) -> Option<ProfileFileScope> {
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
