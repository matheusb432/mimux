use gtl_application::{
    diffs::set_diff_file_reviewed,
    viewer::review_comments::{
        create_viewer_review_comment, delete_viewer_review_comment, edit_viewer_review_comment,
        export_viewer_review::{self, ExportViewerReviewPorts},
    },
};
use gtl_wire::{proto, v1};
use tonic::{Request, Response};

use super::super::{
    run_blocking, run_to_completion,
    status::{ApiResult, GrpcResultExt as _, invalid_request},
    unexpected,
};
use crate::state::AppState;

pub(super) async fn set(
    state: &AppState,
    request: Request<v1::SetDiffFileReviewedRequest>,
) -> ApiResult<v1::SetDiffFileReviewedResponse> {
    let request = proto::diff_review::decode_set(request.into_inner())
        .map_err(|_| invalid_request("file_review"))?;
    let permit = state
        .viewer_review_requests
        .clone()
        .try_acquire_owned()
        .map_err(|_| super::super::status::status(&gtl_models::failure::Failure::Busy))?;
    let state = state.clone();
    run_to_completion(async move {
        let _permit = permit;
        let mut connection = state
            .database
            .connection()
            .await
            .map_err(|error| unexpected(error, "save review progress"))?;
        set_diff_file_reviewed::execute(&request, &mut connection, &state.viewer)
            .await
            .into_grpc()
    })
    .await??;
    Ok(Response::new(v1::SetDiffFileReviewedResponse {}))
}

fn decode_failure(error: proto::viewer::ViewerCodecError) -> tonic::Status {
    match error {
        proto::viewer::ViewerCodecError::InvalidField { field } => invalid_request(field),
        proto::viewer::ViewerCodecError::InvalidMessage
        | proto::viewer::ViewerCodecError::Unrepresentable => invalid_request("review_comment"),
    }
}

fn review_permit(state: &AppState) -> Result<tokio::sync::OwnedSemaphorePermit, tonic::Status> {
    state
        .viewer_review_requests
        .clone()
        .try_acquire_owned()
        .map_err(|_| super::super::status::status(&gtl_models::failure::Failure::Busy))
}

pub(super) async fn create_comment(
    state: &AppState,
    request: Request<v1::CreateViewerReviewCommentRequest>,
) -> ApiResult<v1::CreateViewerReviewCommentResponse> {
    let request = proto::review_comments::decode_create_request(request.into_inner())
        .map_err(decode_failure)?;
    let permit = review_permit(state)?;
    let state = state.clone();
    let id = run_to_completion(async move {
        let _permit = permit;
        let mut connection = state
            .database
            .connection()
            .await
            .map_err(|error| unexpected(error, "save review comment"))?;
        create_viewer_review_comment::execute(
            &request,
            &mut connection,
            &state.viewer,
            &state.user_settings,
        )
        .await
        .into_grpc()
    })
    .await??;
    Ok(Response::new(v1::CreateViewerReviewCommentResponse {
        id: id.into(),
    }))
}

pub(super) async fn edit_comment(
    state: &AppState,
    request: Request<v1::EditViewerReviewCommentRequest>,
) -> ApiResult<v1::EditViewerReviewCommentResponse> {
    let request = proto::review_comments::decode_edit_request(request.into_inner())
        .map_err(decode_failure)?;
    let permit = review_permit(state)?;
    let state = state.clone();
    run_to_completion(async move {
        let _permit = permit;
        let mut connection = state
            .database
            .connection()
            .await
            .map_err(|error| unexpected(error, "edit review comment"))?;
        edit_viewer_review_comment::execute(&request, &mut connection, &state.viewer)
            .await
            .into_grpc()
    })
    .await??;
    Ok(Response::new(v1::EditViewerReviewCommentResponse {}))
}

pub(super) async fn delete_comment(
    state: &AppState,
    request: Request<v1::DeleteViewerReviewCommentRequest>,
) -> ApiResult<v1::DeleteViewerReviewCommentResponse> {
    let request = proto::review_comments::decode_delete_request(request.into_inner())
        .map_err(decode_failure)?;
    let permit = review_permit(state)?;
    let state = state.clone();
    run_to_completion(async move {
        let _permit = permit;
        let mut connection = state
            .database
            .connection()
            .await
            .map_err(|error| unexpected(error, "delete review comment"))?;
        delete_viewer_review_comment::execute(request, &mut connection, &state.viewer)
            .await
            .into_grpc()
    })
    .await??;
    Ok(Response::new(v1::DeleteViewerReviewCommentResponse {}))
}

pub(super) async fn export(
    state: &AppState,
    request: Request<v1::ExportViewerReviewRequest>,
) -> ApiResult<v1::ExportViewerReviewResponse> {
    let request = proto::review_comments::decode_export_request(request.into_inner())
        .map_err(decode_failure)?;
    let permit = review_permit(state)?;
    let state = state.clone();
    let export = run_blocking(move || {
        let _permit = permit;
        export_viewer_review::execute(
            request,
            &state.viewer,
            &state.user_settings,
            &ExportViewerReviewPorts {
                data_root: &state.data_root,
                comments: &state.database,
                renderer: &state.renderer,
                artifacts: &state.artifacts,
                clock: &state.clock,
            },
        )
        .into_grpc()
    })
    .await??;
    Ok(Response::new(
        proto::review_comments::encode_export_response(export),
    ))
}
