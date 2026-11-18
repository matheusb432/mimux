use std::path::{Path, PathBuf};

use gtl_models::{
    failure::{ErrorMeta, ExternalDiagnostic, Failure, ProjectFailure, PublicFailure},
    projects::scope::ProjectScope,
};

/// A readable scope file did not hold a valid default project scope.
#[derive(Debug, thiserror::Error)]
#[error("default project scope at {} is invalid: {source:#}", path.display())]
pub struct ProjectScopeDocumentError {
    path: PathBuf,
    #[source]
    source: anyhow::Error,
}

impl ProjectScopeDocumentError {
    #[must_use]
    pub fn new(path: PathBuf, source: anyhow::Error) -> Self {
        Self { path, source }
    }

    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl PublicFailure for ProjectScopeDocumentError {
    fn failure(&self) -> Failure {
        ProjectFailure::ScopeInvalid {
            path: self.path.clone(),
            diagnostic: ExternalDiagnostic::new(&format!("{:#}", self.source)),
        }
        .into()
    }
}

#[derive(Debug, thiserror::Error, ErrorMeta)]
pub enum ProjectScopeLoadError {
    #[error(transparent)]
    #[meta(failure)]
    InvalidDocument(#[from] ProjectScopeDocumentError),
    #[error(transparent)]
    #[meta(private(Internal))]
    Adapter(#[from] anyhow::Error),
}

/// Persists this machine's default project scope apart from data that moves between machines.
pub trait ProjectScopeStore: Clone + Send + Sync + 'static {
    /// Returns `None` when no scope is stored.
    fn load(&self) -> Result<Option<ProjectScope>, ProjectScopeLoadError>;

    /// Stores `scope`, or removes the stored scope when it is `None`, before returning.
    fn replace(&self, scope: Option<&ProjectScope>) -> anyhow::Result<()>;
}
