use mimux_models::Project;
use thiserror::Error;

pub trait ProjectClient: Send + Sync + 'static {
    fn list_projects(&self) -> Result<Vec<Project>, ProjectClientError>;
}

impl<T: ProjectClient + ?Sized> ProjectClient for std::sync::Arc<T> {
    fn list_projects(&self) -> Result<Vec<Project>, ProjectClientError> {
        (**self).list_projects()
    }
}

#[derive(Debug, Error)]
pub enum ProjectClientError {
    #[error("project source is unavailable: {message}")]
    Unavailable { message: String },
    #[error("project source returned invalid data: {message}")]
    InvalidData { message: String },
}
