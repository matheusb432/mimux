use mimux_client::{
    MimuxClient, request,
    streaming::{StreamConnection, StreamError},
};
use mimux_models::connections::ConfiguredServerPort;
use mimux_wire::pb;

use crate::error::Error;

pub(crate) fn error(status: &tonic::Status) -> Error {
    use mimux_client::{RpcError, RpcErrorKind};
    use mimux_wire::pb::ErrorReason;

    let error = RpcError::from_status(status);
    let message = error.message().to_owned();
    // Without the server's reason, the status code is the only description of the failure.
    let described = || match error.reason() {
        Some(_) => message.clone(),
        None => status.to_string(),
    };
    match error.kind() {
        RpcErrorKind::NotFound => Error::NotFound(message),
        RpcErrorKind::InvalidArgument => Error::InvalidInvocation(message),
        RpcErrorKind::Conflict
            if error.reason() == Some(ErrorReason::ProjectUpdateWarningsUnacknowledged) =>
        {
            Error::Conflict(format!(
                "{message}; acknowledge with --acknowledge: {}",
                project_update_warnings(&error)
            ))
        }
        RpcErrorKind::Conflict => Error::Conflict(message),
        RpcErrorKind::Unavailable => Error::Unavailable(described()),
        RpcErrorKind::Unexpected => Error::Unexpected(described()),
    }
}

fn project_update_warnings(error: &mimux_client::RpcError) -> String {
    use mimux_wire::pb::ProjectUpdateWarning;

    error.detail().map_or_default(|detail| {
        detail
            .project_update_warnings
            .iter()
            .filter_map(|warning| ProjectUpdateWarning::try_from(*warning).ok())
            .map(|warning| match warning {
                ProjectUpdateWarning::MuxSessionRenamed => "mux_session_renamed",
                ProjectUpdateWarning::DirectoryRenamed => "directory_renamed",
                ProjectUpdateWarning::Unspecified => "unspecified",
            })
            .collect::<Vec<_>>()
            .join(", ")
    })
}

pub(crate) async fn connect(port: ConfiguredServerPort) -> Result<MimuxClient, Error> {
    Ok(mimux_client::local_server::connect(port).await?)
}

pub(crate) fn stream_error(error: &StreamError) -> Error {
    Error::Unavailable(error.to_string())
}

/// Opens a stream connection to the server at `port`. Close it before the runtime stops, since
/// dropping it only schedules its closure; [`with_stream_connection`] does.
pub(crate) async fn open_stream_connection(
    client: &MimuxClient,
    port: ConfiguredServerPort,
) -> Result<StreamConnection, Error> {
    let bootstrap = client
        .connections()
        .open_stream_connection(request(pb::OpenStreamConnectionRequest {}))
        .await
        .map_err(|status| error(&status))?
        .into_inner();
    StreamConnection::connect(bootstrap, &format!("http://127.0.0.1:{port}"))
        .await
        .map_err(|error| stream_error(&error))
}

/// Runs `run` over a stream connection to the server at `port`, and closes the connection
/// whatever `run` returns.
pub(crate) async fn with_stream_connection<T>(
    client: &MimuxClient,
    port: ConfiguredServerPort,
    run: impl AsyncFnOnce(&StreamConnection) -> Result<T, Error>,
) -> Result<T, Error> {
    let connection = open_stream_connection(client, port).await?;
    let result = run(&connection).await;
    connection.close().await;
    result
}

#[cfg(test)]
mod tests {
    use mimux_wire::pb::{ErrorDetail, ErrorReason};
    use prost::Message as _;
    use tonic::{Code, Status};

    use super::error;
    use crate::output::ExitCode;

    fn failed(code: Code, reason: Option<ErrorReason>) -> Status {
        let details = reason.map_or_default(|reason| {
            ErrorDetail {
                reason: reason.into(),
                ..ErrorDetail::default()
            }
            .encode_to_vec()
        });
        Status::with_details(code, "diagnostic text", details.into())
    }

    #[test]
    fn rpc_failures_exit_by_reason_and_reasonless_failures_by_transport_code() {
        for (status, exit_code) in [
            (
                failed(Code::NotFound, Some(ErrorReason::ProjectNotFound)),
                ExitCode::NotFound,
            ),
            (
                failed(Code::NotFound, Some(ErrorReason::ProfileNotFound)),
                ExitCode::NotFound,
            ),
            (
                failed(
                    Code::FailedPrecondition,
                    Some(ErrorReason::ProjectAlreadyPaused),
                ),
                ExitCode::Conflict,
            ),
            (
                failed(
                    Code::AlreadyExists,
                    Some(ErrorReason::ProjectMetadataConflict),
                ),
                ExitCode::Conflict,
            ),
            (
                failed(
                    Code::ResourceExhausted,
                    Some(ErrorReason::ProfileProjectLimitReached),
                ),
                ExitCode::Conflict,
            ),
            (
                failed(Code::InvalidArgument, Some(ErrorReason::InvalidArgument)),
                ExitCode::InvalidInvocation,
            ),
            (
                failed(Code::Internal, Some(ErrorReason::Unexpected)),
                ExitCode::Unexpected,
            ),
            (
                failed(Code::Unavailable, Some(ErrorReason::TerminalUnavailable)),
                ExitCode::Unavailable,
            ),
            (
                failed(Code::Aborted, Some(ErrorReason::TerminalCommandNotTyped)),
                ExitCode::Conflict,
            ),
            (failed(Code::Unavailable, None), ExitCode::Unavailable),
            (failed(Code::Unauthenticated, None), ExitCode::Unavailable),
            (failed(Code::Internal, None), ExitCode::Unexpected),
            (failed(Code::Unknown, None), ExitCode::Unexpected),
        ] {
            assert_eq!(error(&status).exit_code(), exit_code, "{status:?}");
        }
    }
}
