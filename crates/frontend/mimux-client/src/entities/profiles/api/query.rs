use std::time::Duration;

use leptos::prelude::*;
use leptos_fetch::{QueryClient, QueryOptions, QueryScopeLocal};
use mimux_models::{Profiles, Project};
use mimux_wire::{GetProfilesApiError, ListProjectsApiError, ProfilesDto, ProjectDto};

use crate::shared::http::{
    client_api_error::{ClientApiError, EndpointApiError, RequestError},
    http_client::HttpClient,
};

pub(crate) type GetProfilesRequestError = EndpointApiError<GetProfilesApiError>;
pub(crate) type ListProjectsRequestError = EndpointApiError<ListProjectsApiError>;

fn get_profiles_query() -> QueryScopeLocal<(), Result<Profiles, GetProfilesRequestError>> {
    QueryScopeLocal::new(|| async {
        let profiles_dto: ProfilesDto = expect_context::<HttpClient>()
            .get_json_with_api_error("/profiles")
            .await?;

        profiles_dto
            .try_into()
            .map_err(|_| ClientApiError::InvalidResponse.into())
    })
    .with_options(profile_query_options())
}

fn list_projects_query() -> QueryScopeLocal<(), Result<Vec<Project>, ListProjectsRequestError>> {
    QueryScopeLocal::new(|| async {
        let project_dtos: Vec<ProjectDto> = expect_context::<HttpClient>()
            .get_json_with_api_error("/projects")
            .await?;

        Ok(project_dtos.into_iter().map(Project::from).collect())
    })
    .with_options(profile_query_options())
}

pub(crate) fn use_get_profiles() -> LocalResource<Result<Profiles, GetProfilesRequestError>> {
    expect_context::<QueryClient>().local_resource(get_profiles_query(), || ())
}

pub(crate) fn use_list_projects() -> LocalResource<Result<Vec<Project>, ListProjectsRequestError>> {
    expect_context::<QueryClient>().local_resource(list_projects_query(), || ())
}

pub(crate) fn invalidate_profile_queries() {
    let query_client = expect_context::<QueryClient>();
    query_client.invalidate_query_scope(get_profiles_query());
    query_client.invalidate_query_scope(list_projects_query());
}

pub(super) async fn reconcile_profile_queries_after_mutation<Error>(
    query_client: QueryClient,
    result: &Result<(), Error>,
) where
    Error: RequestError,
{
    let requires_reconciliation = match result {
        Ok(()) => true,
        Err(error) => error.requires_reconciliation(),
    };
    if !requires_reconciliation {
        return;
    }

    query_client.invalidate_query_scope(get_profiles_query());
    query_client.invalidate_query_scope(list_projects_query());
    let _ = query_client
        .fetch_query_local(get_profiles_query(), ())
        .await;
}

fn profile_query_options() -> QueryOptions {
    QueryOptions::new()
        .with_stale_time(Duration::from_secs(30))
        .with_gc_time(Duration::from_mins(5))
}
