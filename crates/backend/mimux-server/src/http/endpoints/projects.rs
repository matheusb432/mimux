//! Project HTTP endpoints.

use axum::{Json, extract::State};
use mimux_application::projects::list_projects::{self, ListProjects, ListProjectsError};
use mimux_wire::ProjectDto;
use utoipa_axum::{router::OpenApiRouter, routes};

use crate::{
    http::{
        error::{ApiResult, endpoint_errors},
        route::ApiRoute,
    },
    state::AppState,
};

const LIST_PROJECTS_ROUTE: ApiRoute = ApiRoute::new("/projects", "listProjects", "projects");

endpoint_errors! {
    ListProjectsError => ListProjectsApiError,
    {}
}

pub(super) fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::default().routes(routes!(list))
}

#[utoipa::path(
    get,
    path = LIST_PROJECTS_ROUTE.path(),
    operation_id = LIST_PROJECTS_ROUTE.operation_id(),
    responses(
        (status = 200, description = "Managed projects sorted by project id.", body = [ProjectDto]),
        ListProjectsApiError,
    ),
    tag = LIST_PROJECTS_ROUTE.tag(),
)]
async fn list(State(state): State<AppState>) -> ApiResult<Json<Vec<ProjectDto>>> {
    let projects = list_projects::execute(ListProjects, &state.projects).await?;
    Ok(Json(projects.iter().map(ProjectDto::from).collect()))
}
