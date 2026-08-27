use crate::output::ExitCode;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{0}")]
    InvalidInvocation(String),
    #[error("{0}")]
    Unavailable(String),
    #[error("{0}")]
    Conflict(String),
    #[error("{0}")]
    Unexpected(String),
}

impl Error {
    pub const fn exit_code(&self) -> ExitCode {
        match self {
            Self::InvalidInvocation(_) => ExitCode::InvalidInvocation,
            Self::Unavailable(_) => ExitCode::Unavailable,
            Self::Conflict(_) => ExitCode::Conflict,
            Self::Unexpected(_) => ExitCode::Unexpected,
        }
    }
}
