use std::time::Duration;

use leptos::prelude::*;
use leptos_fetch::{QueryClient, QueryOptions, QueryScopeLocal};
use mimux_client::{MimuxClient, request};
use mimux_models::{CmdPaletteAction, CmdPaletteMenuGraph, ProfileId, ProfileKeybarConfiguration};
use mimux_wire::v1::{
    GetProfileCommandPaletteRequest, GetProfileKeybarRequest, ListCommandPaletteActionsRequest,
};

use crate::{
    entities::profiles::api::query::{ActiveProfileResource, active_profile_id},
    shared::grpc::RequestError,
};

pub(crate) type ProfileCommandPaletteResource =
    LocalResource<Result<CmdPaletteMenuGraph, RequestError>>;
pub(crate) type ProfileKeybarResource =
    LocalResource<Result<ProfileKeybarConfiguration, RequestError>>;

pub(super) fn command_palette_actions_query()
-> QueryScopeLocal<(), Result<Vec<CmdPaletteAction>, RequestError>> {
    QueryScopeLocal::new(list_command_palette_actions).with_options(command_palette_query_options())
}

pub(super) fn profile_command_palette_query()
-> QueryScopeLocal<ProfileId, Result<CmdPaletteMenuGraph, RequestError>> {
    QueryScopeLocal::new(get_profile_command_palette).with_options(command_palette_query_options())
}

pub(super) fn profile_keybar_query()
-> QueryScopeLocal<ProfileId, Result<ProfileKeybarConfiguration, RequestError>> {
    QueryScopeLocal::new(get_profile_keybar).with_options(command_palette_query_options())
}

pub(crate) fn use_list_command_palette_actions()
-> LocalResource<Result<Vec<CmdPaletteAction>, RequestError>> {
    expect_context::<QueryClient>().local_resource(command_palette_actions_query(), || ())
}

pub(crate) fn use_get_profile_command_palette(
    profile_id: ProfileId,
) -> ProfileCommandPaletteResource {
    let profile_id = StoredValue::new(profile_id);
    expect_context::<QueryClient>().local_resource(profile_command_palette_query(), move || {
        profile_id.get_value()
    })
}

pub(crate) fn use_get_profile_keybar(profile_id: ProfileId) -> ProfileKeybarResource {
    let profile_id = StoredValue::new(profile_id);
    expect_context::<QueryClient>()
        .local_resource(profile_keybar_query(), move || profile_id.get_value())
}

pub(crate) fn use_active_profile_command_palette(
    active_profile_resource: ActiveProfileResource,
) -> LocalResource<Option<Result<CmdPaletteMenuGraph, RequestError>>> {
    expect_context::<QueryClient>().local_resource(profile_command_palette_query(), move || {
        active_profile_id(active_profile_resource)
    })
}

pub(crate) fn use_active_profile_keybar(
    active_profile_resource: ActiveProfileResource,
) -> LocalResource<Option<Result<ProfileKeybarConfiguration, RequestError>>> {
    expect_context::<QueryClient>().local_resource(profile_keybar_query(), move || {
        active_profile_id(active_profile_resource)
    })
}

pub(super) async fn reconcile_action_queries_after_mutation<T>(
    query_client: QueryClient,
    result: &Result<T, RequestError>,
) {
    let requires_reconciliation = match result {
        Ok(_) => true,
        Err(error) => error.requires_reconciliation(),
    };
    if !requires_reconciliation {
        return;
    }

    query_client.invalidate_query_scope(command_palette_actions_query());
    let _ = query_client
        .fetch_query_local(command_palette_actions_query(), ())
        .await;
}

pub(crate) fn invalidate_command_palette_action_queries() {
    expect_context::<QueryClient>().invalidate_query_scope(command_palette_actions_query());
}

pub(crate) fn invalidate_profile_command_palette_query(profile_id: ProfileId) {
    expect_context::<QueryClient>().invalidate_query(profile_command_palette_query(), profile_id);
}

pub(crate) fn invalidate_profile_keybar_query(profile_id: ProfileId) {
    expect_context::<QueryClient>().invalidate_query(profile_keybar_query(), profile_id);
}

async fn list_command_palette_actions() -> Result<Vec<CmdPaletteAction>, RequestError> {
    let response = expect_context::<MimuxClient>()
        .command_palette()
        .list_command_palette_actions(request(ListCommandPaletteActionsRequest {}))
        .await?;

    response
        .into_inner()
        .actions
        .into_iter()
        .map(CmdPaletteAction::try_from)
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| RequestError::InvalidResponse)
}

async fn get_profile_command_palette(
    profile_id: ProfileId,
) -> Result<CmdPaletteMenuGraph, RequestError> {
    let response = expect_context::<MimuxClient>()
        .command_palette()
        .get_profile_command_palette(request(GetProfileCommandPaletteRequest {
            profile_id: *profile_id.as_ref(),
        }))
        .await?;
    response
        .into_inner()
        .command_palette
        .ok_or(RequestError::InvalidResponse)?
        .try_into()
        .map_err(|_| RequestError::InvalidResponse)
}

async fn get_profile_keybar(
    profile_id: ProfileId,
) -> Result<ProfileKeybarConfiguration, RequestError> {
    let response = expect_context::<MimuxClient>()
        .command_palette()
        .get_profile_keybar(request(GetProfileKeybarRequest {
            profile_id: *profile_id.as_ref(),
        }))
        .await?;
    response
        .into_inner()
        .keybar
        .ok_or(RequestError::InvalidResponse)?
        .try_into()
        .map_err(|_| RequestError::InvalidResponse)
}

fn command_palette_query_options() -> QueryOptions {
    QueryOptions::new()
        .with_stale_time(Duration::from_secs(30))
        .with_gc_time(Duration::from_mins(5))
}
