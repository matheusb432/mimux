use std::time::Duration;

use leptos::prelude::*;
use leptos_fetch::{QueryClient, QueryOptions, QueryScopeLocal};
use mimux_client::{MimuxClient, request};
use mimux_models::{Profile, ProfileId};
use mimux_wire::pb::{
    ErrorReason, GetActiveProfileRequest, GetProfileRequest, ListProfilesRequest,
};

use crate::shared::grpc::RequestError;

pub(crate) type ProfilesResource = LocalResource<Result<Vec<Profile>, RequestError>>;
pub(crate) type ProfileResource = LocalResource<Result<Profile, RequestError>>;
pub(crate) type ActiveProfileResource = LocalResource<Result<Option<Profile>, RequestError>>;

fn profiles_query() -> QueryScopeLocal<(), Result<Vec<Profile>, RequestError>> {
    QueryScopeLocal::new(list_profiles).with_options(profile_query_options())
}

fn active_profile_query() -> QueryScopeLocal<(), Result<Option<Profile>, RequestError>> {
    QueryScopeLocal::new(get_active_profile).with_options(profile_query_options())
}

fn profile_query() -> QueryScopeLocal<ProfileId, Result<Profile, RequestError>> {
    QueryScopeLocal::new(get_profile).with_options(profile_query_options())
}

pub(crate) fn use_list_profiles() -> ProfilesResource {
    expect_context::<QueryClient>().local_resource(profiles_query(), || ())
}

pub(crate) fn use_get_active_profile() -> ActiveProfileResource {
    expect_context::<QueryClient>().local_resource(active_profile_query(), || ())
}

pub(crate) fn use_get_profile(profile_id: ProfileId) -> ProfileResource {
    let profile_id = StoredValue::new(profile_id);
    expect_context::<QueryClient>().local_resource(profile_query(), move || profile_id.get_value())
}

pub(crate) fn active_profile_id(
    active_profile_resource: ActiveProfileResource,
) -> Option<ProfileId> {
    active_profile_resource.with(|profile_result| {
        profile_result
            .as_ref()
            .and_then(|result| result.as_ref().ok())
            .and_then(|profile| profile.as_ref().map(Profile::id))
    })
}

pub(crate) fn invalidate_profile_queries() {
    let query_client = expect_context::<QueryClient>();
    query_client.invalidate_query_scope(profiles_query());
    query_client.invalidate_query_scope(profile_query());
    query_client.invalidate_query_scope(active_profile_query());
}

pub(crate) async fn reconcile_profile_queries_after_mutation<T>(
    query_client: QueryClient,
    result: &Result<T, RequestError>,
) {
    let requires_reconciliation = match result {
        Ok(_) => true,
        Err(error) => {
            error.requires_reconciliation()
                || error.has_api_reason(ErrorReason::ProfileAppearanceInUse)
                || error.has_api_reason(ErrorReason::ProfileAppearanceConflict)
        }
    };
    if !requires_reconciliation {
        return;
    }

    query_client.invalidate_query_scope(profiles_query());
    query_client.invalidate_query_scope(profile_query());
    query_client.invalidate_query_scope(active_profile_query());
    let _ = query_client.fetch_query_local(profiles_query(), ()).await;
    let _ = query_client
        .fetch_query_local(active_profile_query(), ())
        .await;
}

pub(crate) async fn reconcile_profile_after_update<T>(
    query_client: QueryClient,
    profile_id: ProfileId,
    result: &Result<T, RequestError>,
) {
    let should_refetch = result.is_ok()
        || result.as_ref().is_err_and(|error| {
            error.requires_reconciliation()
                || error.has_api_reason(ErrorReason::ProjectOrderConflict)
        });
    if !should_refetch {
        return;
    }

    query_client.invalidate_query_scope(profiles_query());
    query_client.invalidate_query_scope(active_profile_query());
    query_client.invalidate_query(profile_query(), profile_id);
    let _ = query_client
        .fetch_query_local(profile_query(), &profile_id)
        .await;
}

async fn list_profiles() -> Result<Vec<Profile>, RequestError> {
    expect_context::<MimuxClient>()
        .profiles()
        .list_profiles(request(ListProfilesRequest {}))
        .await?
        .into_inner()
        .try_into()
        .map_err(|_| RequestError::InvalidResponse)
}

async fn get_active_profile() -> Result<Option<Profile>, RequestError> {
    let response = expect_context::<MimuxClient>()
        .profiles()
        .get_active_profile(request(GetActiveProfileRequest {}))
        .await;
    match response {
        Ok(response) => response
            .into_inner()
            .profile
            .ok_or(RequestError::InvalidResponse)?
            .try_into()
            .map(Some)
            .map_err(|_| RequestError::InvalidResponse),
        Err(error) => {
            let error = RequestError::from(error);
            if error.has_api_reason(ErrorReason::NotFound) {
                Ok(None)
            } else {
                Err(error)
            }
        }
    }
}

async fn get_profile(profile_id: ProfileId) -> Result<Profile, RequestError> {
    expect_context::<MimuxClient>()
        .profiles()
        .get_profile(request(GetProfileRequest {
            profile_id: *profile_id.as_ref(),
        }))
        .await?
        .into_inner()
        .profile
        .ok_or(RequestError::InvalidResponse)?
        .try_into()
        .map_err(|_| RequestError::InvalidResponse)
}

fn profile_query_options() -> QueryOptions {
    QueryOptions::new()
        .with_stale_time(Duration::from_secs(30))
        .with_gc_time(Duration::from_mins(5))
}
