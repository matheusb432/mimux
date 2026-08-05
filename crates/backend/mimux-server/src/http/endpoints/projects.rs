//! `GET /projects`: thin translation over the projects application slice.

use axum::{
    Json,
    extract::State,
    http::StatusCode,
    response::{IntoResponse, Response},
};
use mimux_application::projects::list_projects::{self, ListProjects};
use mimux_wire::ProjectDto;

use crate::state::AppState;

pub async fn handle(State(state): State<AppState>) -> Response {
    let projects = state.projects.clone();
    match tokio::task::spawn_blocking(move || list_projects::execute(ListProjects, &projects)).await
    {
        Ok(Ok(projects)) => {
            Json(projects.iter().map(ProjectDto::from).collect::<Vec<_>>()).into_response()
        }
        Ok(Err(list_projects::Error::ProjectClient(_))) | Err(_) => {
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}
