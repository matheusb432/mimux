mod identity;
mod markdown_file;
mod markdown_line;
mod note_frontmatter;
mod note_text;
mod project_rename;
mod store;
mod sync_artifact;
mod task_attachments;
mod task_directory_watcher;
mod task_folder;
mod task_index;
mod trash;

use std::path::{Path, PathBuf};

pub use identity::{DuplicateTaskFiles, TaskGraphFiles};
pub use markdown_file::{
    FrontmatterParseError, FrontmatterSerializeError, FrontmatterView, MarkdownFile,
    MarkdownFileError,
};
pub use project_rename::ObsidianProjectTaskFilesClient;
pub use store::{FiledTasks, ObsidianStore, ObsidianStoreError};
pub use task_directory_watcher::{
    ChangedTaskDirectories, TaskDirectoryWatchError, TaskDirectoryWatcher,
};

fn project_snapshot_path(project_directory: &Path) -> Option<PathBuf> {
    let mut file_name = project_directory.file_name()?.to_os_string();
    file_name.push(".md");
    Some(project_directory.join(file_name))
}

fn project_snapshot_backup_path(project_directory: &Path) -> Option<PathBuf> {
    project_snapshot_path(project_directory).map(|path| path.with_extension("backup.md"))
}

#[cfg(test)]
pub(crate) use identity::task_directory_scan_count;
