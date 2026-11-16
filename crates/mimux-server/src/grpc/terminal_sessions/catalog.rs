use mimux_application::terminal::get_terminal_catalog::{self, GetTerminalCatalogError};
use mimux_models::ProfileId;
use mimux_wire::pb::{ErrorReason, GetTerminalCatalogRequest, GetTerminalCatalogResponse};
use tonic::{Code, Response, Status};

use crate::{
    grpc::{error_detail, invalid_argument, logged_status},
    state::AppState,
};

pub(super) async fn get(
    request: GetTerminalCatalogRequest,
    state: &AppState,
) -> Result<Response<GetTerminalCatalogResponse>, Status> {
    let profile_id =
        ProfileId::try_new(request.profile_id).map_err(|_| invalid_argument("profile_id"))?;
    let catalog = get_terminal_catalog::execute(
        profile_id,
        &state.local_machine,
        &state.database,
        &state.db,
        state.terminal.clone(),
        &state.remote_hosts.snapshot(),
    )
    .await
    .map_err(|error| match error {
        GetTerminalCatalogError::ProfileNotFound(_) => Status::not_found("profile not found"),
        GetTerminalCatalogError::Inspection(_) => logged_status(
            "reading terminal catalog failed",
            &error,
            Code::Unavailable,
            "terminal sessions are unavailable",
            error_detail(ErrorReason::TerminalUnavailable),
        ),
        GetTerminalCatalogError::Unexpected(_) => logged_status(
            "reading terminal catalog failed",
            &error,
            Code::Internal,
            "terminal catalog is unavailable",
            error_detail(ErrorReason::Unexpected),
        ),
    })?;
    Ok(Response::new(catalog.into()))
}
