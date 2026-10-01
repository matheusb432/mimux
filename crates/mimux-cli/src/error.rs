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
