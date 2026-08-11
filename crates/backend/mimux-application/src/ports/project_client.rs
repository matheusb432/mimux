use mimux_models::Project;
use thiserror::Error;

#[allow(async_fn_in_trait)]
pub trait ProjectClient: Send + Sync + 'static {
    async fn list_projects(&self) -> Result<Vec<Project>, ProjectClientError>;
}

#[derive(Debug, Error)]
pub enum ProjectClientError {
    #[error("project source is unavailable: {message}")]
    Unavailable { message: String },
    #[error("project source returned invalid data: {message}")]
    InvalidData { message: String },
}
