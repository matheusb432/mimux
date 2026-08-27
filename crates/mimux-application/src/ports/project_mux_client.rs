use mimux_models::{ProjectPath, SessionName};
use thiserror::Error;

#[allow(async_fn_in_trait)]
pub trait ProjectMuxClient: Send + Sync + 'static {
    async fn session_names(&self) -> Result<Vec<SessionName>, ProjectMuxClientError>;

    async fn create_session(
        &self,
        session_name: &SessionName,
        directory: &ProjectPath,
    ) -> Result<(), ProjectMuxClientError>;
}

#[derive(Debug, Error)]
pub enum ProjectMuxClientError {
    #[error("multiplexer session already exists: {session_name}")]
    AlreadyExists { session_name: SessionName },
    #[error("failed to inspect multiplexer sessions: {message}")]
    Inspection { message: String },
    #[error("failed to create multiplexer session: {message}")]
    Creation { message: String },
}
