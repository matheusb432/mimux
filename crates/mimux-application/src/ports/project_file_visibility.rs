use std::path::Path;

use mimux_models::{ProjectFileIgnoreMode, ProjectId};

use super::FileDirectoryEntry;

pub trait ProjectFileVisibility: Send + Sync + 'static {
    fn visible_entries(
        &self,
        project_id: &ProjectId,
        configured_root: &Path,
        directory: &Path,
        mode: ProjectFileIgnoreMode,
        entries: Vec<FileDirectoryEntry>,
    ) -> Vec<FileDirectoryEntry>;
}
