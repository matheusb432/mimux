use mimux_client::local_server::{InstanceSelectionError, LocalServerError};

use crate::output::ExitCode;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{0}")]
    InvalidInvocation(String),
    #[error("{0}")]
    Unavailable(String),
    #[error(transparent)]
    TailscaleUnavailable(#[from] mimux_models::connections::TailscaleUnavailable),
    #[error("{0}")]
    Conflict(String),
    #[error("{0}")]
    NotFound(String),
    #[error("{0}")]
    Unexpected(String),
}

impl Error {
    pub const fn exit_code(&self) -> ExitCode {
        match self {
            Self::InvalidInvocation(_) => ExitCode::InvalidInvocation,
            Self::Unavailable(_) | Self::TailscaleUnavailable(_) => ExitCode::Unavailable,
            Self::Conflict(_) => ExitCode::Conflict,
            Self::NotFound(_) => ExitCode::NotFound,
            Self::Unexpected(_) => ExitCode::Unexpected,
        }
    }
}

impl From<LocalServerError> for Error {
    fn from(error: LocalServerError) -> Self {
        let message = error.to_string();
        match error {
            LocalServerError::InstanceSelection(
                InstanceSelectionError::ConfigurationOverrideEmpty
                | InstanceSelectionError::ConfigurationInvalid { .. }
                | InstanceSelectionError::ConfiguredPortInvalid { .. }
                | InstanceSelectionError::EnvironmentPortInvalid,
            ) => Self::InvalidInvocation(message),
            LocalServerError::InstanceSelection(
                InstanceSelectionError::ConfigurationUnreadable { .. },
            ) => Self::Unexpected(message),
            LocalServerError::InstanceSelection(
                InstanceSelectionError::ConfigurationDirectoryUnavailable,
            )
            | LocalServerError::DataDirectoryUnavailable
            | LocalServerError::DatabaseDirectoryUnavailable
            | LocalServerError::StateDirectoryUnavailable
            | LocalServerError::CredentialMissing { .. }
            | LocalServerError::CredentialPermissionsUnreadable(_)
            | LocalServerError::CredentialUnreadable(_)
            | LocalServerError::CredentialInvalid(_)
            | LocalServerError::CredentialHeaderInvalid
            | LocalServerError::SocketUnlocatable { .. }
            | LocalServerError::Unreachable(_)
            | LocalServerError::LoopbackUnreachable(_) => Self::Unavailable(message),
        }
    }
}
