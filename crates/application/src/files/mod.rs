pub mod list;
pub mod read;

use std::path::{Path, PathBuf};

fn absolute_path(raw: &str) -> Option<PathBuf> {
    (!raw.is_empty() && Path::new(raw).is_absolute()).then(|| PathBuf::from(raw))
}
