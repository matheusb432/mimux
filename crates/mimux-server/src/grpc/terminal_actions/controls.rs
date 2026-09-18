use mimux_application::terminal_controls::{
    TerminalControlsError, create_terminal_controls, delete_terminal_controls,
    list_terminal_control_appearances, list_terminal_controls, update_terminal_control_appearance,
    update_terminal_controls,
};
use mimux_models::terminal_controls::{
    TerminalControlAppearanceRevision, TerminalControlTarget, TerminalControlWidget,
    TerminalControlsId, TerminalControlsRevision, TerminalControlsTitle,
};
use mimux_wire::{decode_terminal_control_opacity_behavior, pb};
use tonic::{Code, Request, Response, Status};

use crate::{
    grpc::{acquire_database_connection, error_detail, invalid_argument, logged_status, status},
    state::AppState,
};

fn controls_id(id: i64) -> Result<TerminalControlsId, Status> {
    TerminalControlsId::try_new(id).map_err(|_| invalid_argument("terminal_controls_id"))
}
fn revision(value: i64) -> Result<TerminalControlsRevision, Status> {
    TerminalControlsRevision::try_new(value).map_err(|_| invalid_argument("expected_revision"))
}
fn appearance_revision(value: i64) -> Result<TerminalControlAppearanceRevision, Status> {
    TerminalControlAppearanceRevision::try_new(value)
        .map_err(|_| invalid_argument("expected_revision"))
}
fn controls_error(error: TerminalControlsError) -> Status {
    let (code, reason, message) = match error {
        TerminalControlsError::NotFound | TerminalControlsError::ControlNotFound => (
            Code::NotFound,
            pb::ErrorReason::NotFound,
            "terminal controls or action not found",
        ),
        TerminalControlsError::Conflict => (
            Code::Aborted,
            pb::ErrorReason::TerminalControlsConflict,
            "control arrangement changed since it was loaded",
        ),
        TerminalControlsError::TitleAlreadyExists => (
            Code::AlreadyExists,
            pb::ErrorReason::AlreadyExists,
            "control arrangement title already exists",
        ),
        TerminalControlsError::InUse => (
            Code::FailedPrecondition,
            pb::ErrorReason::TerminalSetupInUse,
            "control arrangement is in use",
        ),
        TerminalControlsError::LimitReached => (
            Code::ResourceExhausted,
            pb::ErrorReason::TerminalSetupLimitReached,
            "control arrangement limit reached",
        ),
        TerminalControlsError::Unexpected(error) => {
            return logged_status(
                "terminal controls operation failed",
                &error,
                Code::Internal,
                "terminal controls operation failed",
                error_detail(pb::ErrorReason::Unexpected),
            );
        }
    };
    status(code, message, error_detail(reason))
}

pub(super) async fn list_terminal_control_appearances(
    state: &AppState,
    _: Request<pb::ListTerminalControlAppearancesRequest>,
) -> Result<Response<pb::ListTerminalControlAppearancesResponse>, Status> {
    let mut connection = acquire_database_connection(&state.database).await?;
    let appearances = list_terminal_control_appearances::execute(
        list_terminal_control_appearances::ListTerminalControlAppearances,
        &mut connection,
    )
    .await
    .map_err(controls_error)?;
    Ok(Response::new(pb::ListTerminalControlAppearancesResponse {
        appearances: appearances.iter().map(Into::into).collect(),
    }))
}

pub(super) async fn update_terminal_control_appearance(
    state: &AppState,
    request: Request<pb::UpdateTerminalControlAppearanceRequest>,
) -> Result<Response<pb::UpdateTerminalControlAppearanceResponse>, Status> {
    let request = request.into_inner();
    let target = match request.target.ok_or_else(|| invalid_argument("target"))? {
        pb::update_terminal_control_appearance_request::Target::Widget(widget) => {
            TerminalControlTarget::Widget(
                TerminalControlWidget::try_from(widget.as_str())
                    .map_err(|_| invalid_argument("widget"))?,
            )
        }
        pb::update_terminal_control_appearance_request::Target::TerminalActionId(id) => {
            TerminalControlTarget::Action(
                mimux_models::TerminalActionId::try_new(id)
                    .map_err(|_| invalid_argument("terminal_action_id"))?,
            )
        }
    };
    let command = update_terminal_control_appearance::UpdateTerminalControlAppearance {
        target,
        expected_revision: appearance_revision(request.expected_revision)?,
        opacity_behavior: decode_terminal_control_opacity_behavior(request.opacity_behavior)
            .map_err(|_| invalid_argument("opacity_behavior"))?,
    };
    let mut connection = acquire_database_connection(&state.database).await?;
    update_terminal_control_appearance::execute(command, &mut connection)
        .await
        .map_err(controls_error)?;
    Ok(Response::new(
        pb::UpdateTerminalControlAppearanceResponse {},
    ))
}

pub(super) async fn list_terminal_controls(
    state: &AppState,
    _: Request<pb::ListTerminalControlsRequest>,
) -> Result<Response<pb::ListTerminalControlsResponse>, Status> {
    let mut connection = acquire_database_connection(&state.database).await?;
    let result = list_terminal_controls::execute(
        list_terminal_controls::ListTerminalControls,
        &mut connection,
    )
    .await
    .map_err(controls_error)?;
    Ok(Response::new(pb::ListTerminalControlsResponse {
        controls: result.iter().map(Into::into).collect(),
    }))
}
pub(super) async fn create_terminal_controls(
    state: &AppState,
    request: Request<pb::CreateTerminalControlsRequest>,
) -> Result<Response<pb::CreateTerminalControlsResponse>, Status> {
    let request = request.into_inner();
    let command = create_terminal_controls::CreateTerminalControls {
        title: TerminalControlsTitle::try_new(request.title)
            .map_err(|_| invalid_argument("title"))?,
        variants: request
            .variants
            .ok_or_else(|| invalid_argument("variants"))?
            .try_into()
            .map_err(|_| invalid_argument("variants"))?,
    };
    let mut connection = acquire_database_connection(&state.database).await?;
    let id = create_terminal_controls::execute(command, &mut connection)
        .await
        .map_err(controls_error)?;
    Ok(Response::new(pb::CreateTerminalControlsResponse {
        terminal_controls_id: *id.as_ref(),
    }))
}
pub(super) async fn update_terminal_controls(
    state: &AppState,
    request: Request<pb::UpdateTerminalControlsRequest>,
) -> Result<Response<pb::UpdateTerminalControlsResponse>, Status> {
    let request = request.into_inner();
    let command = update_terminal_controls::UpdateTerminalControls {
        id: controls_id(request.terminal_controls_id)?,
        expected_revision: revision(request.expected_revision)?,
        changes: request
            .changes
            .ok_or_else(|| invalid_argument("changes"))?
            .try_into()
            .map_err(|_| invalid_argument("changes"))?,
    };
    let mut connection = acquire_database_connection(&state.database).await?;
    update_terminal_controls::execute(command, &mut connection)
        .await
        .map_err(controls_error)?;
    Ok(Response::new(pb::UpdateTerminalControlsResponse {}))
}
pub(super) async fn delete_terminal_controls(
    state: &AppState,
    request: Request<pb::DeleteTerminalControlsRequest>,
) -> Result<Response<pb::DeleteTerminalControlsResponse>, Status> {
    let request = request.into_inner();
    let command = delete_terminal_controls::DeleteTerminalControls {
        id: controls_id(request.terminal_controls_id)?,
        expected_revision: revision(request.expected_revision)?,
    };
    let mut connection = acquire_database_connection(&state.database).await?;
    delete_terminal_controls::execute(command, &mut connection)
        .await
        .map_err(controls_error)?;
    Ok(Response::new(pb::DeleteTerminalControlsResponse {}))
}
