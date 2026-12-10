//! The folder of Mimux's configuration file, beside which the windows keep their own files.

use std::path::Path;

/// The folder holding the configuration file at `configuration`.
#[must_use]
pub fn path(configuration: &Path) -> &Path {
    configuration.parent().unwrap_or_else(|| Path::new("."))
}
