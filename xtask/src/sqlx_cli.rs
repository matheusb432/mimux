use std::{
    ffi::OsString,
    path::{Path, PathBuf},
};

use anyhow::{Context as _, Result, bail};

use crate::process;

const VERSION: &str = "0.9.0";

/// Returns the `sqlx` on `PATH` once it reports the pinned version. The machine's global toolset
/// provides it, as `mise install` does from `mise.toml` for contributors and CI.
pub(crate) fn find() -> Result<PathBuf> {
    let executable = PathBuf::from("sqlx");
    let output = process::output_path(
        "sqlx-cli version check",
        &executable,
        &[OsString::from("--version")],
    )
    .with_context(|| {
        format!("sqlx-cli {VERSION} must be on PATH; `mise install` installs the pinned version")
    })?;
    let reported = String::from_utf8_lossy(&output.stdout);
    if !output.status.success() || !matches_version(&reported) {
        bail!(
            "the sqlx on PATH reports `{}`, but this repository needs sqlx-cli {VERSION}; `mise install` installs it",
            reported.trim()
        );
    }
    Ok(executable)
}

// `sqlite://` parses a Windows drive as the URL authority.
pub(crate) fn sqlite_url(database_path: &Path) -> String {
    let path = database_path.display().to_string();
    let path = if cfg!(windows) {
        path.replace('\\', "/")
    } else {
        path
    };
    format!("sqlite:{path}")
}

fn matches_version(output: &str) -> bool {
    output.split_whitespace().any(|part| part == VERSION)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn installed_version_must_match_exactly() {
        assert!(matches_version("sqlx-cli-sqlx 0.9.0\n"));
        assert!(!matches_version("sqlx-cli-sqlx 0.8.6\n"));
    }
}
