use mimux_client::local_server::LocalServerError;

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
            LocalServerError::ConfigurationOverrideEmpty
            | LocalServerError::ConfigurationInvalid { .. }
            | LocalServerError::ConfiguredPortInvalid { .. }
            | LocalServerError::EnvironmentPortInvalid => Self::InvalidInvocation(message),
            LocalServerError::ConfigurationUnreadable { .. } => Self::Unexpected(message),
            LocalServerError::ConfigurationDirectoryUnavailable
            | LocalServerError::DataDirectoryUnavailable
            | LocalServerError::DatabaseDirectoryUnavailable
            | LocalServerError::StateDirectoryUnavailable
            | LocalServerError::CredentialMissing { .. }
            | LocalServerError::CredentialPermissionsUnreadable(_)
            | LocalServerError::CredentialUnreadable(_)
            | LocalServerError::CredentialInvalid(_)
            | LocalServerError::CredentialHeaderInvalid
            | LocalServerError::Unreachable(_) => Self::Unavailable(message),
        }
    }
}
