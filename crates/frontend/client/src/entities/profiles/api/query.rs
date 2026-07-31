use std::time::Duration;

use leptos::prelude::*;
use leptos_fetch::{QueryClient, QueryOptions, QueryScopeLocal};
use models::{Profiles, Project};
use wire::{ProfilesDto, ProjectDto};

use crate::shared::http::{ClientApiError, HttpClient};

fn profiles_query() -> QueryScopeLocal<(), Result<Profiles, ClientApiError>> {
    QueryScopeLocal::new(|| async {
        let profiles_dto: ProfilesDto =
            expect_context::<HttpClient>().get_json("/profiles").await?;

        profiles_dto
            .try_into()
            .map_err(|_| ClientApiError::InvalidResponse)
    })
    .with_options(profile_query_options())
}

fn projects_query() -> QueryScopeLocal<(), Result<Vec<Project>, ClientApiError>> {
    QueryScopeLocal::new(|| async {
        let project_dtos: Vec<ProjectDto> =
            expect_context::<HttpClient>().get_json("/projects").await?;

        project_dtos
            .into_iter()
            .map(Project::try_from)
            .collect::<Result<_, _>>()
            .map_err(|_| ClientApiError::InvalidResponse)
    })
    .with_options(profile_query_options())
}

pub(crate) fn use_get_profiles() -> LocalResource<Result<Profiles, ClientApiError>> {
    expect_context::<QueryClient>().local_resource(profiles_query(), || ())
}

pub(crate) fn use_get_projects() -> LocalResource<Result<Vec<Project>, ClientApiError>> {
    expect_context::<QueryClient>().local_resource(projects_query(), || ())
}

pub(crate) fn invalidate_profile_queries() {
    let query_client = expect_context::<QueryClient>();
    query_client.invalidate_query_scope(profiles_query());
    query_client.invalidate_query_scope(projects_query());
}

pub(super) async fn reconcile_profile_queries_after_mutation(result: &Result<(), ClientApiError>) {
    let requires_reconciliation = match result {
        Ok(()) => true,
        Err(error) => error.requires_reconciliation(),
    };
    if !requires_reconciliation {
        return;
    }

    invalidate_profile_queries();
    let _ = expect_context::<QueryClient>()
        .fetch_query_local(profiles_query(), ())
        .await;
}

fn profile_query_options() -> QueryOptions {
    QueryOptions::new()
        .with_stale_time(Duration::from_secs(30))
        .with_gc_time(Duration::from_mins(5))
}
