//! Project HTTP endpoints.

use axum::{Json, extract::State};
use mimux_application::projects::list_projects::{self, ListProjects, ListProjectsError};
use mimux_wire::{ListProjectsApiError, ProjectDto};
use utoipa_axum::{router::OpenApiRouter, routes};

use crate::{
    http::{
        error::{ApiError, ApiResult, endpoint_error_responses},
        route::ApiRoute,
    },
    state::AppState,
};

const LIST_PROJECTS_ROUTE: ApiRoute = ApiRoute::new("/projects", "listProjects", "projects");

endpoint_error_responses! {
    ListProjectsErrorResponses(ListProjectsApiError) {
        Unavailable => SERVICE_UNAVAILABLE [Unavailable],
    }
}

impl From<ListProjectsError> for ApiError<ListProjectsApiError> {
    fn from(error: ListProjectsError) -> Self {
        match error {
            ListProjectsError::Unexpected(inner) => Self::logged_with_body(
                "ListProjectsError",
                &inner,
                ListProjectsApiError::Unavailable,
            ),
        }
    }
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
        ListProjectsErrorResponses,
    ),
    tag = LIST_PROJECTS_ROUTE.tag(),
)]
async fn list(
    State(state): State<AppState>,
) -> ApiResult<Json<Vec<ProjectDto>>, ListProjectsApiError> {
    let projects = list_projects::execute(ListProjects, &state.projects).await?;
    Ok(Json(projects.iter().map(ProjectDto::from).collect()))
}

#[cfg(test)]
mod tests {
    use std::io;

    use axum::{body::to_bytes, http::StatusCode, response::IntoResponse as _};
    use mimux_application::ports::ProjectClientError;

    use super::*;

    #[tokio::test]
    async fn project_source_failures_use_the_service_unavailable_contract() {
        let error = ListProjectsError::Unexpected(ProjectClientError::unavailable(
            "project tracker",
            io::Error::other("offline"),
        ));
        let response = ApiError::from(error).into_response();

        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
        let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&body).unwrap(),
            serde_json::json!({ "code": "unavailable" }),
        );
    }
}
