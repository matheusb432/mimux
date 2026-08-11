pub(crate) mod files;
pub(crate) mod profiles;
pub(crate) mod projects;

use utoipa_axum::router::OpenApiRouter;

use crate::state::AppState;

pub(crate) fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::default()
        .merge(files::router())
        .merge(profiles::router())
        .merge(projects::router())
}
