use std::time::Duration;

use leptos::prelude::*;
use leptos_fetch::{QueryClient, QueryOptions, QueryScopeLocal};
use mimux_client::{MimuxClient, request};
use mimux_models::Project;
use mimux_wire::v1::ListProjectsRequest;

use crate::shared::grpc::{EndpointApiError, RequestError, invalid_response};

pub(crate) type ListProjectsRequestError = EndpointApiError;

fn list_projects_query() -> QueryScopeLocal<(), Result<Vec<Project>, ListProjectsRequestError>> {
    QueryScopeLocal::new(|| async {
        let response = expect_context::<MimuxClient>()
            .projects()
            .list_projects(request(ListProjectsRequest {}))
            .await?;

        response
            .into_inner()
            .projects
            .into_iter()
            .map(Project::try_from)
            .collect::<Result<Vec<_>, _>>()
            .map_err(|_| invalid_response())
    })
    .with_options(
        QueryOptions::new()
            .with_stale_time(Duration::from_secs(30))
            .with_gc_time(Duration::from_mins(5)),
    )
}

pub(crate) fn use_list_projects() -> LocalResource<Result<Vec<Project>, ListProjectsRequestError>> {
    expect_context::<QueryClient>().local_resource(list_projects_query(), || ())
}

pub(crate) fn invalidate_project_queries() {
    expect_context::<QueryClient>().invalidate_query_scope(list_projects_query());
}

pub(crate) async fn reconcile_project_queries_after_mutation<Error>(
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

    query_client.invalidate_query_scope(list_projects_query());
    let _ = query_client
        .fetch_query_local(list_projects_query(), ())
        .await;
}
