use std::{
    error::Error,
    path::{Path, PathBuf},
};

use pwf_models::project::ProjectIdentity;

/// Reports the filesystem state after staged project task files commit.
#[derive(Debug)]
pub enum ProjectTaskFilesRenameCommit {
    /// The destination is installed and the source backup is removed.
    Complete,
    /// The destination is installed, but the source backup remains.
    BackupRetained {
        /// Retained backup directory.
        path: PathBuf,
        /// Backup removal failure.
        source: anyhow::Error,
    },
}

/// Commits or discards one staged project task-file rename.
pub trait StagedProjectTaskFilesRename: Send + 'static {
    /// Concrete adapter failure.
    type Error: Error + Send + Sync + 'static;

    /// Installs the staged destination and removes the source.
    fn commit(self) -> Result<ProjectTaskFilesRenameCommit, Self::Error>;

    /// Removes the staged destination without changing the source.
    fn discard(self) -> Result<(), Self::Error>;
}

/// Stages project task-file relocation and identity rewriting.
pub trait ProjectTaskFilesClient: Clone + Send + Sync + 'static {
    /// Concrete adapter failure.
    type Error: Error + Send + Sync + 'static;
    /// Staged rename owned by this adapter.
    type StagedRename: StagedProjectTaskFilesRename<Error = Self::Error>;

    /// Reports whether a task directory can be installed at `destination`: it must be missing
    /// or an empty directory.
    fn destination_is_available(&self, destination: &Path) -> Result<bool, Self::Error>;

    /// Copies and rewrites project task files without changing the source.
    fn stage_project_rename(
        &self,
        source: &Path,
        destination: &Path,
        current: &ProjectIdentity,
        next: &ProjectIdentity,
    ) -> Result<Self::StagedRename, Self::Error>;
}
