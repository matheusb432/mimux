pub mod get_profile_file_scope;
pub mod get_upload_file_constraints;
pub mod list_directory;
pub mod read_file;
pub mod search_files;
pub mod upload_file;

#[cfg(test)]
mod test_support;

use std::path::{Path, PathBuf};

fn absolute_path(raw: &str) -> Option<PathBuf> {
    (!raw.is_empty() && Path::new(raw).is_absolute()).then(|| PathBuf::from(raw))
}
