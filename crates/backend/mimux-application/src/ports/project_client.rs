use mimux_models::Project;
use thiserror::Error;

#[allow(async_fn_in_trait)]
pub trait ProjectClient: Send + Sync + 'static {
    async fn list_projects(&self) -> Result<Vec<Project>, ProjectClientError>;
}

#[derive(Debug, Error)]
pub enum ProjectClientError {
    #[error("project source is unavailable: {message}")]
    Unavailable {
        message: String,
        #[source]
        source: Box<dyn std::error::Error + Send + Sync>,
    },
    #[error("project source returned invalid data: {message}")]
    InvalidData {
        message: String,
        #[source]
        source: Box<dyn std::error::Error + Send + Sync>,
    },
}

impl ProjectClientError {
    pub fn unavailable(
        message: impl Into<String>,
        source: impl std::error::Error + Send + Sync + 'static,
    ) -> Self {
        Self::Unavailable {
            message: message.into(),
            source: Box::new(source),
        }
    }

    pub fn invalid_data(
        message: impl Into<String>,
        source: impl std::error::Error + Send + Sync + 'static,
    ) -> Self {
        Self::InvalidData {
            message: message.into(),
            source: Box::new(source),
        }
    }
}
