use mimux_models::connections::ConfiguredServerPort;
#[cfg(target_os = "linux")]
pub(crate) mod desktop_client;

use mimux_client::MimuxClient;
use tonic::metadata::MetadataValue;

use crate::error::Error;

pub(crate) fn error(status: &tonic::Status) -> Error {
    use mimux_client::RpcError;
    use mimux_wire::pb::ErrorReason;
    use tonic::Code;

    let error = RpcError::from_status(status);
    let message = error.message().to_owned();
    match error.reason() {
        Some(
            ErrorReason::ProjectNotFound
            | ErrorReason::ProfileNotFound
            | ErrorReason::ProfileProjectNotFound
            | ErrorReason::TerminalActionNotFound
            | ErrorReason::NotFound,
        ) => Error::NotFound(message),
        Some(
            ErrorReason::InvalidArgument
            | ErrorReason::PathMustBeAbsolute
            | ErrorReason::NotDirectory
            | ErrorReason::NotFile
            | ErrorReason::InvalidFileName
            | ErrorReason::FileTooLarge
            | ErrorReason::TerminalActionInvalidDefinition
            | ErrorReason::CommandPaletteInvalidConfiguration
            | ErrorReason::InvalidSessionSelection
            | ErrorReason::PairingInvalid
            | ErrorReason::PairingOriginRequired,
        ) => Error::InvalidInvocation(message),
        Some(
            ErrorReason::AlreadyExists
            | ErrorReason::ProfileAlreadyExists
            | ErrorReason::ProjectMetadataConflict
            | ErrorReason::ProjectAlreadyActive
            | ErrorReason::ProjectAlreadyPaused
            | ErrorReason::ProfileProjectLimitReached
            | ErrorReason::ProjectOrderConflict
            | ErrorReason::ProfileAppearanceInUse
            | ErrorReason::ProfileAppearanceConflict
            | ErrorReason::ProfileAppearancesExhausted
            | ErrorReason::ProfileLayoutConflict
            | ErrorReason::ProfileTerminalSessionNotManaged
            | ErrorReason::ProfileTerminalCapacityReached
            | ErrorReason::TerminalActionAlreadyExists
            | ErrorReason::TerminalActionLimitReached
            | ErrorReason::TerminalActionInUse
            | ErrorReason::TerminalActionConflict
            | ErrorReason::TerminalSetupInUse
            | ErrorReason::TerminalSetupLimitReached
            | ErrorReason::TerminalControlsConflict
            | ErrorReason::PushSubscriptionsExhausted
            | ErrorReason::PairingCapacityReached
            | ErrorReason::UploadDestinationChanged
            | ErrorReason::Busy
            | ErrorReason::LanEnabledOnAnotherPort
            | ErrorReason::TailscaleConflict,
        ) => Error::Conflict(message),
        Some(ErrorReason::ProjectUpdateWarningsUnacknowledged) => Error::Conflict(format!(
            "{message}; acknowledge with --acknowledge: {}",
            project_update_warnings(&error)
        )),
        Some(
            ErrorReason::AutostartUnavailable
            | ErrorReason::TailscaleUnavailable
            | ErrorReason::ConnectionAddressUnavailable
            | ErrorReason::LanPortUnavailable
            | ErrorReason::PairingAttemptsExhausted,
        ) => Error::Unavailable(message),
        Some(_) => Error::Unexpected(message),
        None => match error.code() {
            Code::NotFound => Error::NotFound(message),
            Code::InvalidArgument => Error::InvalidInvocation(message),
            Code::AlreadyExists | Code::Aborted | Code::FailedPrecondition => {
                Error::Conflict(message)
            }
            Code::Unavailable
            | Code::DeadlineExceeded
            | Code::ResourceExhausted
            | Code::Unauthenticated => Error::Unavailable(status.to_string()),
            _ => Error::Unexpected(status.to_string()),
        },
    }
}

fn project_update_warnings(error: &mimux_client::RpcError) -> String {
    use mimux_wire::pb::ProjectUpdateWarning;

    error
        .detail()
        .map(|detail| {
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
        .unwrap_or_default()
}

pub(crate) async fn connect(port: ConfiguredServerPort) -> Result<MimuxClient, Error> {
    let credential = crate::host_credential::read()?;
    let authorization = format!("Bearer {}", credential.expose())
        .parse::<MetadataValue<_>>()
        .map_err(|_| Error::Unavailable("the host credential is invalid".to_owned()))?;
    MimuxClient::connect_authenticated(format!("http://127.0.0.1:{port}"), authorization)
        .await
        .map_err(|error| Error::Unavailable(format!("connecting to Mimux failed: {error}")))
}

#[cfg(test)]
mod tests {
    use mimux_wire::pb::{ErrorDetail, ErrorReason};
    use prost::Message as _;
    use tonic::{Code, Status};

    use super::error;
    use crate::output::ExitCode;

    fn failed(code: Code, reason: Option<ErrorReason>) -> Status {
        let details = reason
            .map(|reason| {
                ErrorDetail {
                    reason: reason.into(),
                    ..ErrorDetail::default()
                }
                .encode_to_vec()
            })
            .unwrap_or_default();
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
                ExitCode::Unexpected,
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
