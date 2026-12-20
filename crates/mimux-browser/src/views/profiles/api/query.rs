use leptos::prelude::*;
use leptos_fetch::{QueryClient, QueryScopeLocal};
use mimux_client::{MimuxClient, request};
use mimux_models::{Profile, ProfileId};
use mimux_wire::pb::{self, ErrorReason, GetActiveProfileRequest, ListProfilesRequest};

use crate::{
    app::catalog_changes::catalog_query_options,
    shared::{
        grpc::RequestError,
        snapshot_store::{SnapshotStore, latest_answer, snapshot_format::SnapshotEntryName},
    },
};

pub(crate) type ProfilesResource = Memo<Option<Result<Vec<Profile>, RequestError>>>;
pub(crate) type ProfileResource = LocalResource<Result<Profile, RequestError>>;
pub(crate) type ActiveProfileMemo = Memo<Option<Result<Option<Profile>, RequestError>>>;

const ACTIVE_PROFILE_SNAPSHOT: SnapshotEntryName = SnapshotEntryName::new("profiles.active");
const PROFILES_SNAPSHOT: SnapshotEntryName = SnapshotEntryName::new("profiles.list");

#[derive(Clone, Copy)]
struct ActiveProfileContext(ActiveProfileMemo);

#[derive(Clone, Copy)]
struct ProfilesContext(ProfilesResource);

/// Owns the active profile and the profile list until the app shell is disposed, starting from
/// the snapshot's while their first answers load.
pub(crate) fn provide_active_profile() {
    let query_client = expect_context::<QueryClient>();
    let snapshot = expect_context::<SnapshotStore>();
    seed_profile_queries(query_client, snapshot);
    let active = query_client.local_resource(active_profile_query(), || ());
    let active = Memo::new(move |previous| {
        let next = active
            .get()
            .or_else(|| query_client.get_cached_query(active_profile_query(), ()));
        latest_answer(next, previous)
    });
    let profiles = query_client.local_resource(profiles_query(), || ());
    let profiles = Memo::new(move |previous| {
        let next = profiles
            .get()
            .or_else(|| query_client.get_cached_query(profiles_query(), ()));
        latest_answer(next, previous)
    });
    provide_context(ActiveProfileContext(active));
    provide_context(ProfilesContext(profiles));
    snapshot.follow(
        ACTIVE_PROFILE_SNAPSHOT,
        move || active.track(),
        move || {
            active
                .try_with_untracked(|active| {
                    active
                        .as_ref()?
                        .as_ref()
                        .ok()?
                        .as_ref()
                        .map(pb::Profile::from)
                })
                .flatten()
        },
    );
    snapshot.follow(
        PROFILES_SNAPSHOT,
        move || profiles.track(),
        move || {
            profiles
                .try_with_untracked(|profiles| {
                    profiles
                        .as_ref()?
                        .as_ref()
                        .ok()
                        .map(|profiles| pb::ListProfilesResponse::from(profiles.as_slice()))
                })
                .flatten()
        },
    );
}

/// Caches the snapshot's profiles as stale answers, which their resources show at once and
/// refresh in the background.
fn seed_profile_queries(query_client: QueryClient, snapshot: SnapshotStore) {
    if let Some(profile) = snapshot
        .restore::<pb::Profile>(ACTIVE_PROFILE_SNAPSHOT)
        .and_then(|profile| Profile::try_from(profile).ok())
    {
        query_client.set_query_local(active_profile_query(), (), Ok(Some(profile)));
        query_client.invalidate_query(active_profile_query(), ());
    }
    if let Some(profiles) = snapshot
        .restore::<pb::ListProfilesResponse>(PROFILES_SNAPSHOT)
        .and_then(|response| Vec::<Profile>::try_from(response).ok())
    {
        query_client.set_query_local(profiles_query(), (), Ok(profiles));
        query_client.invalidate_query(profiles_query(), ());
    }
}

fn profiles_query() -> QueryScopeLocal<(), Result<Vec<Profile>, RequestError>> {
    QueryScopeLocal::new(list_profiles).with_options(catalog_query_options())
}

fn active_profile_query() -> QueryScopeLocal<(), Result<Option<Profile>, RequestError>> {
    QueryScopeLocal::new(get_active_profile).with_options(catalog_query_options())
}

fn profile_query() -> QueryScopeLocal<ProfileId, Result<Profile, RequestError>> {
    QueryScopeLocal::new(get_profile).with_options(catalog_query_options())
}

#[derive(Clone, Copy)]
pub(crate) enum ProfileQuery {
    Active,
    List,
    Detail(ProfileId),
}

impl ProfileQuery {
    pub(crate) fn fetching(self, client: QueryClient) -> Signal<bool> {
        match self {
            Self::Active => client.subscribe_is_fetching_local(active_profile_query(), || ()),
            Self::List => client.subscribe_is_fetching_local(profiles_query(), || ()),
            Self::Detail(id) => client.subscribe_is_fetching_local(profile_query(), move || id),
        }
    }

    pub(crate) fn retry(self, client: QueryClient) {
        match self {
            Self::Active => client.invalidate_query(active_profile_query(), ()),
            Self::List => client.invalidate_query(profiles_query(), ()),
            Self::Detail(id) => client.invalidate_query(profile_query(), id),
        };
    }
}

pub(crate) fn use_list_profiles() -> ProfilesResource {
    expect_context::<ProfilesContext>().0
}

pub(crate) fn use_get_active_profile() -> ActiveProfileMemo {
    expect_context::<ActiveProfileContext>().0
}

pub(crate) fn use_get_profile(profile_id: ProfileId) -> ProfileResource {
    let profile_id = StoredValue::new(profile_id);
    expect_context::<QueryClient>().local_resource(profile_query(), move || profile_id.get_value())
}

pub(crate) fn active_profile_id(active_profile_resource: ActiveProfileMemo) -> Option<ProfileId> {
    active_profile_resource.with(|profile_result| {
        profile_result
            .as_ref()
            .and_then(|result| result.as_ref().ok())
            .and_then(|profile| profile.as_ref().map(Profile::id))
    })
}

pub(crate) fn invalidate_profile_queries() {
    invalidate_profile_queries_with_client(expect_context::<QueryClient>());
}

pub(crate) fn invalidate_profile_queries_with_client(query_client: QueryClient) {
    query_client.invalidate_query_scope(profiles_query());
    query_client.invalidate_query_scope(profile_query());
    query_client.invalidate_query_scope(active_profile_query());
    crate::views::files::api::get_profile_file_scope::invalidate_profile_file_scope(query_client);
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
                || error.has_api_reason(ErrorReason::ProfileLayoutConflict)
                || error.has_api_reason(ErrorReason::ProfileNameConflict)
                || error.has_api_reason(ErrorReason::ProfileAlreadyExists)
        }
    };
    if !requires_reconciliation {
        return;
    }

    invalidate_profile_queries_with_client(query_client);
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
    crate::views::files::api::get_profile_file_scope::invalidate_profile_file_scope(query_client);
    query_client.invalidate_query(profile_query(), profile_id);
    let _ = query_client
        .fetch_query_local(profile_query(), &profile_id)
        .await;
}

async fn list_profiles() -> Result<Vec<Profile>, RequestError> {
    let response = expect_context::<MimuxClient>()
        .profiles()
        .list_profiles(request(ListProfilesRequest {}))
        .await?;
    if let Some(snapshot) = use_context::<SnapshotStore>() {
        snapshot.refreshed(PROFILES_SNAPSHOT);
    }
    response
        .into_inner()
        .try_into()
        .map_err(|_| RequestError::InvalidResponse)
}

async fn get_active_profile() -> Result<Option<Profile>, RequestError> {
    let response = expect_context::<MimuxClient>()
        .profiles()
        .get_active_profile(request(GetActiveProfileRequest {}))
        .await;
    if response.is_ok()
        && let Some(snapshot) = use_context::<SnapshotStore>()
    {
        snapshot.mark_fresh();
        snapshot.refreshed(ACTIVE_PROFILE_SNAPSHOT);
    }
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
                let client = expect_context::<MimuxClient>();
                let initialized = client
                    .profiles()
                    .ensure_active_profile(request(mimux_wire::pb::EnsureActiveProfileRequest {}))
                    .await?
                    .into_inner();
                expect_context::<QueryClient>().invalidate_query_scope(profiles_query());
                let profile = ProfileId::try_new(initialized.profile_id)
                    .map_err(|_| RequestError::InvalidResponse)?;
                get_profile(profile).await.map(Some)
            } else {
                Err(error)
            }
        }
    }
}

async fn get_profile(profile_id: ProfileId) -> Result<Profile, RequestError> {
    Ok(expect_context::<MimuxClient>()
        .get_profile(profile_id)
        .await?)
}
