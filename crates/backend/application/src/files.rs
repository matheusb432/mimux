mod access;

pub mod list_directory;
pub mod read_file;

#[cfg(test)]
mod test_support;

use std::path::{Path, PathBuf};

fn absolute_path(raw: &str) -> Option<PathBuf> {
    (!raw.is_empty() && Path::new(raw).is_absolute()).then(|| PathBuf::from(raw))
}
