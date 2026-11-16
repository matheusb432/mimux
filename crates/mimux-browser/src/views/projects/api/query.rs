use std::time::Duration;

use leptos::prelude::*;
use leptos_fetch::{QueryClient, QueryOptions, QueryScopeLocal};
use mimux_client::{MimuxClient, request};
use mimux_models::{Project, ProjectId};
use mimux_wire::pb::{self, GetProjectRequest, ListProjectsRequest};

use crate::shared::{
    grpc::RequestError,
    snapshot_store::{SnapshotStore, latest_answer, snapshot_format::SnapshotEntryName},
};

pub(crate) type ProjectCatalog = Memo<Option<Result<Vec<Project>, RequestError>>>;

const PROJECTS_SNAPSHOT: SnapshotEntryName = SnapshotEntryName::new("projects");

#[derive(Clone, Copy)]
struct ProjectCatalogResource(ProjectCatalog);

/// Owns one query resource until the app shell is disposed, starting from the snapshot's
/// projects while the first answer loads.
pub(crate) fn provide_project_catalog() {
    let grpc_client = expect_context::<MimuxClient>();
    let query_client = expect_context::<QueryClient>();
    let snapshot = expect_context::<SnapshotStore>();
    if let Some(projects) = snapshot
        .restore::<pb::ListProjectsResponse>(PROJECTS_SNAPSHOT)
        .and_then(|response| {
            response
                .projects
                .into_iter()
                .map(Project::try_from)
                .collect::<Result<Vec<_>, _>>()
                .ok()
        })
    {
        query_client.set_query_local(list_projects_query(grpc_client.clone()), (), Ok(projects));
        query_client.invalidate_query(list_projects_query(grpc_client.clone()), ());
    }
    let resource = query_client.local_resource(list_projects_query(grpc_client.clone()), || ());
    let catalog = Memo::new(move |previous| {
        let next = resource.get().or_else(|| {
            query_client.get_cached_query(list_projects_query(grpc_client.clone()), ())
        });
        latest_answer(next, previous)
    });
    provide_context(ProjectCatalogResource(catalog));
    snapshot.follow(
        PROJECTS_SNAPSHOT,
        move || catalog.track(),
        move || {
            catalog
                .try_with_untracked(|catalog| {
                    let projects = catalog.as_ref()?.as_ref().ok()?;
                    Some(pb::ListProjectsResponse {
                        projects: projects.iter().map(pb::Project::from).collect(),
                    })
                })
                .flatten()
        },
    );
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
            // Catalog changes reload them, on a timer while their stream is down.
            .with_stale_time(Duration::from_mins(30)),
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

pub(crate) fn use_list_projects() -> ProjectCatalog {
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

pub(crate) fn invalidate_project_scopes(query_client: QueryClient, grpc_client: &MimuxClient) {
    query_client.invalidate_query_scope(list_projects_query(grpc_client.clone()));
    query_client.invalidate_query_scope(project_query(grpc_client.clone()));
    crate::views::files::api::get_profile_file_scope::invalidate_profile_file_scope(query_client);
}

pub(crate) fn invalidate_project_queries() {
    invalidate_project_scopes(
        expect_context::<QueryClient>(),
        &expect_context::<MimuxClient>(),
    );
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

    invalidate_project_scopes(query_client, grpc_client);
    let _ = query_client
        .fetch_query_local(list_projects_query(grpc_client.clone()), ())
        .await;
}
