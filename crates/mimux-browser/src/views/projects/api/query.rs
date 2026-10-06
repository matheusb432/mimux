use std::time::Duration;

use leptos::prelude::*;
use leptos_fetch::{QueryClient, QueryOptions, QueryScopeLocal};
use mimux_client::{MimuxClient, request};
use mimux_models::{Project, ProjectId};
use mimux_wire::pb::{GetProjectRequest, ListProjectsRequest};

use crate::shared::grpc::RequestError;

#[derive(Clone, Copy)]
struct ProjectCatalogResource(LocalResource<Result<Vec<Project>, RequestError>>);

/// Owns one query resource until the app shell is disposed.
pub(crate) fn provide_project_catalog() {
    let grpc_client = expect_context::<MimuxClient>();
    let resource =
        expect_context::<QueryClient>().local_resource(list_projects_query(grpc_client), || ());
    provide_context(ProjectCatalogResource(resource));
}

fn list_projects_query(
    grpc_client: MimuxClient,
) -> QueryScopeLocal<(), Result<Vec<Project>, RequestError>> {
    QueryScopeLocal::new(move || {
        let grpc_client = grpc_client.clone();
        async move {
            let response = grpc_client
                .projects()
                .list_projects(request(ListProjectsRequest {}))
                .await?;

            response
                .into_inner()
                .projects
                .into_iter()
                .map(Project::try_from)
                .collect::<Result<Vec<_>, _>>()
                .map_err(|_| RequestError::InvalidResponse)
        }
    })
    .with_options(
        QueryOptions::new()
            .with_gc_time(Duration::from_mins(30))
            .with_stale_time(Duration::from_mins(30))
            .with_refetch_interval(Duration::from_mins(30)),
    )
}

fn project_query(
    grpc_client: MimuxClient,
) -> QueryScopeLocal<ProjectId, Result<Project, RequestError>> {
    QueryScopeLocal::new(move |project_id: ProjectId| {
        let grpc_client = grpc_client.clone();
        async move {
            grpc_client
                .projects()
                .get_project(request(GetProjectRequest {
                    project_id: project_id.to_string(),
                }))
                .await?
                .into_inner()
                .project
                .ok_or(RequestError::InvalidResponse)?
                .try_into()
                .map_err(|_| RequestError::InvalidResponse)
        }
    })
    .with_options(
        QueryOptions::new()
            .with_stale_time(Duration::from_secs(30))
            .with_gc_time(Duration::from_mins(5)),
    )
}

pub(crate) fn use_list_projects() -> LocalResource<Result<Vec<Project>, RequestError>> {
    expect_context::<ProjectCatalogResource>().0
}

pub(crate) fn use_get_project(
    project_id: ProjectId,
) -> LocalResource<Result<Project, RequestError>> {
    let project_id = StoredValue::new(project_id);
    let grpc_client = expect_context::<MimuxClient>();
    expect_context::<QueryClient>()
        .local_resource(project_query(grpc_client), move || project_id.get_value())
}

pub(crate) fn invalidate_project_queries() {
    let query_client = expect_context::<QueryClient>();
    let grpc_client = expect_context::<MimuxClient>();
    query_client.invalidate_query_scope(list_projects_query(grpc_client.clone()));
    query_client.invalidate_query_scope(project_query(grpc_client));
    crate::views::files::api::get_profile_file_scope::invalidate_profile_file_scope(query_client);
}

pub(crate) async fn reconcile_project_queries_after_mutation(
    query_client: QueryClient,
    grpc_client: &MimuxClient,
    result: &Result<(), RequestError>,
) {
    let requires_reconciliation = match result {
        Ok(()) => true,
        Err(error) => error.requires_reconciliation(),
    };
    if !requires_reconciliation {
        return;
    }

    let catalog_query = list_projects_query(grpc_client.clone());
    query_client.invalidate_query_scope(catalog_query.clone());
    query_client.invalidate_query_scope(project_query(grpc_client.clone()));
    crate::views::files::api::get_profile_file_scope::invalidate_profile_file_scope(query_client);
    let _ = query_client.fetch_query_local(catalog_query, ()).await;
}
