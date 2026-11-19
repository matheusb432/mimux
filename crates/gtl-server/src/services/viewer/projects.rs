use gtl_application::projects::list_viewer_projects;
use gtl_models::failure::{ErrorClass, Failure, ProjectFailure, Resource};
use gtl_wire::{proto, v1};
use tonic::{Request, Response, Status};

use super::super::{
    run_blocking,
    status::{GrpcResultExt as _, invalid_request, private, status},
    unexpected,
};
use crate::{state::AppState, viewer_runtime};

pub(super) async fn list_viewer_projects(
    state: &AppState,
    request: Request<v1::ListViewerProjectsRequest>,
) -> Result<Response<v1::ListViewerProjectsResponse>, Status> {
    let request = proto::viewer::projects::decode_list(request.into_inner())
        .map_err(|_| invalid_request("page"))?;
    let scope = super::super::project::scope_for_filter(state, request.scope).await?;
    let status = request.status;
    if matches!(
        request.sort,
        Some(
            gtl_models::settings::ProjectsSort::Changes
                | gtl_models::settings::ProjectsSort::ChangesAscending
                | gtl_models::settings::ProjectsSort::Branch
                | gtl_models::settings::ProjectsSort::BranchDescending
        )
    ) {
        refresh_status_index(state, status, scope.clone()).await?;
    }
    let query = list_viewer_projects::ScopedViewerProjects { request, scope };
    let catalogue = state
        .database
        .catalogue_projects()
        .await
        .map_err(|error| project_catalogue_error(&error))?;
    let mut connection = state
        .database
        .connection()
        .await
        .map_err(|error| project_catalogue_error(&error))?;
    let page = list_viewer_projects::execute(&query, &catalogue, &mut connection)
        .await
        .map_err(|error| project_catalogue_error(&error))?;
    Ok(Response::new(proto::viewer::projects::encode_page(&page)))
}

const STATUS_INDEX_DEADLINE: std::time::Duration = std::time::Duration::from_secs(25);

async fn refresh_status_index(
    state: &AppState,
    status: gtl_models::projects::catalogue::ProjectStatusFilter,
    scope: Option<gtl_models::projects::scope::ProjectScope>,
) -> Result<(), Status> {
    let state = state.clone();
    tokio::time::timeout(STATUS_INDEX_DEADLINE, async move {
        let _request = state
            .viewer_project_index_requests
            .clone()
            .acquire_owned()
            .await
            .map_err(|_| private(ErrorClass::Unavailable, "project sorting stopped"))?;
        let _permit = state
            .viewer_project_status_workers
            .clone()
            .acquire_owned()
            .await
            .map_err(|_| private(ErrorClass::Unavailable, "project status workers stopped"))?;
        let catalogue = state
            .database
            .catalogue_projects()
            .await
            .map_err(|error| project_catalogue_error(&error))?;
        let candidates = async {
            let mut connection = state.database.connection().await?;
            list_viewer_projects::status_refresh_candidates(
                status,
                scope.as_ref(),
                &catalogue,
                &mut connection,
            )
            .await
        }
        .await
        .map_err(|error| project_catalogue_error(&error))?;
        let checks = state
            .project_statuses
            .fresh(candidates.clone())
            .await
            .map_err(|error| super::super::status::status(&error))?;
        async {
            let mut connection = state.database.connection().await?;
            for (project, check) in candidates.iter().zip(checks) {
                gtl_application::projects::status_index::record(
                    project,
                    check.viewer.as_ref(),
                    &catalogue,
                    &mut connection,
                )
                .await?;
            }
            Ok::<_, anyhow::Error>(())
        }
        .await
        .map_err(|error| project_catalogue_error(&error))
    })
    .await
    .map_err(|_| private(ErrorClass::DeadlineExceeded, "project sorting timed out"))?
}

pub(super) async fn get_viewer_project_status(
    state: &AppState,
    request: Request<v1::GetViewerProjectStatusRequest>,
) -> Result<Response<v1::GetViewerProjectStatusResponse>, Status> {
    let request = proto::viewer::projects::decode_get_status(request.into_inner())
        .map_err(|_| invalid_request("project_id"))?;
    let _admission = state
        .viewer_project_status_requests
        .clone()
        .try_acquire_owned()
        .map_err(|_| status(&Failure::Busy))?;
    let state = state.clone();
    let status = tokio::time::timeout(std::time::Duration::from_secs(30), async move {
        let _permit = state
            .viewer_project_status_workers
            .clone()
            .acquire_owned()
            .await
            .map_err(|_| private(ErrorClass::Unavailable, "project status workers stopped"))?;
        let catalogue = state
            .database
            .catalogue_projects()
            .await
            .map_err(|error| unexpected(error, "read project catalogue"))?;
        let project = {
            let mut connection = state
                .database
                .connection()
                .await
                .map_err(|error| unexpected(error, "open project database"))?;
            list_viewer_projects::get_project(&request.project_id, &catalogue, &mut connection)
                .await
                .map_err(|error| unexpected(error, "get viewer project"))?
                .ok_or_else(project_gone)?
        };
        let check = state
            .project_statuses
            .fresh(vec![project.clone()])
            .await
            .map_err(|error| status(&error))?
            .pop()
            .ok_or_else(|| unexpected("no status read", "get viewer project status"))?;
        let status = check
            .viewer
            .ok_or_else(|| unexpected("status read failed", "get viewer project status"))?;
        let mut connection = state
            .database
            .connection()
            .await
            .map_err(|error| unexpected(error, "open project database"))?;
        gtl_application::projects::status_index::record(
            &project,
            Some(&status),
            &catalogue,
            &mut connection,
        )
        .await
        .map_err(|error| unexpected(error, "index project status"))?;
        Ok::<_, Status>(status)
    })
    .await
    .map_err(|_| private(ErrorClass::DeadlineExceeded, "project status timed out"))??;
    Ok(Response::new(
        proto::viewer::projects::encode_project_status(status),
    ))
}

pub(super) async fn open_viewer_project(
    state: &AppState,
    request: Request<v1::OpenViewerProjectRequest>,
) -> Result<Response<v1::OpenViewerProjectResponse>, Status> {
    use gtl_application::projects::open_viewer_project::{self, OpenProjectComparison};
    let project = proto::viewer::projects::decode_open(request.into_inner())
        .map_err(|_| invalid_request("comparison"))?;
    let repositories = state
        .projects
        .list_managed_projects()
        .await
        .map_err(|error| project_catalogue_error(&error))?;
    let state = state.clone();
    let runtime_state = state.clone();
    let work = run_blocking(move || {
        open_viewer_project::execute(
            OpenProjectComparison {
                project,
                repositories,
            },
            &state.git,
            &state.viewer,
        )
    })
    .await?
    .into_grpc()?;
    let tab_id = work.ticket().tab_id.into();
    viewer_runtime::spawn_recipe(runtime_state, work);
    Ok(Response::new(v1::OpenViewerProjectResponse { tab_id }))
}

pub(super) async fn open_unpushed_project_diffs(
    state: &AppState,
    _request: Request<v1::OpenUnpushedProjectDiffsRequest>,
) -> Result<Response<v1::OpenUnpushedProjectDiffsResponse>, Status> {
    use gtl_application::{
        projects::build_recipes::{self, BuildProjectRecipes},
        recipes::{RecipeBatch, RecipeOp, RecipeTarget},
    };
    use gtl_models::recipes::RecipeBatchId;

    let repos = state
        .projects
        .list_projects(None)
        .await
        .map_err(|error| project_catalogue_error(&error))?;
    let request = BuildProjectRecipes {
        repos,
        operation: RecipeOp::Diff {
            target: RecipeTarget::Unpushed { pinned: None },
        },
    };
    let state = state.clone();
    let runtime_state = state.clone();
    let built = run_blocking(move || build_recipes::execute(request, &state.git, &state.database))
        .await?
        .map_err(|error| unexpected(error, "build project diff recipes"))?;
    let opened_count = u32::try_from(built.recipes.len()).unwrap_or(u32::MAX);
    if !built.recipes.is_empty() {
        viewer_runtime::open_recipe_batch(
            &runtime_state,
            RecipeBatch {
                batch_id: RecipeBatchId::generate(),
                recipes: built.recipes,
            },
        )
        .map_err(|error| unexpected(error, "open project diff batch"))?;
    }
    Ok(Response::new(v1::OpenUnpushedProjectDiffsResponse {
        opened_count,
        warnings: built.notes.into_iter().map(|note| note.text).collect(),
    }))
}

pub(super) async fn update_viewer_project(
    state: &AppState,
    request: Request<v1::UpdateViewerProjectRequest>,
) -> Result<Response<v1::UpdateViewerProjectResponse>, Status> {
    use gtl_application::projects::update_viewer_project::{self};
    let request = proto::viewer::projects::decode_update(request.into_inner())
        .map_err(|error| invalid_request(error.field().unwrap_or("project")))?;
    let mut connection = state
        .database
        .connection()
        .await
        .map_err(|error| unexpected(error, "open project database"))?;
    update_viewer_project::execute(
        request,
        state.database.project_catalogue().as_ref(),
        &mut connection,
    )
    .await
    .into_grpc()?;
    Ok(Response::new(v1::UpdateViewerProjectResponse {}))
}

pub(super) fn project_catalogue_error(error: &impl std::fmt::Debug) -> Status {
    tracing::warn!(error = ?error, "viewer project catalogue is unavailable");
    status(&ProjectFailure::CatalogueUnavailable)
}

fn project_gone() -> Status {
    status(&Failure::Gone {
        resource: Resource::Project,
    })
}
