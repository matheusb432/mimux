//! Starts mimux-gui for the picker's Open desktop command.
//!
//! `cargo install` puts `mimux-gui` beside `mimux`, so the executable's directory is searched
//! before `PATH`. The window outlives the picker: it runs in its own process group with its output
//! detached from the picker's terminal once it confirms its settings bus. A launch that fails
//! before then reports what the window printed instead of writing over the picker's screen.

use std::{
    ffi::OsStr,
    os::unix::fs::PermissionsExt as _,
    path::{Path, PathBuf},
    process::{ExitStatus, Stdio},
    time::Duration,
};

use mimux_models::connections::ConfiguredServerPort;
use tokio::{io::AsyncReadExt as _, process::Child, time::Instant};

use super::desktop::{self, DesktopRequestError};
use crate::error::Error;

const PROGRAM_NAME: &str = "mimux-gui";
/// Points the window at the picker's configuration, as the CLI reads it.
const CONFIGURATION_VARIABLE: &str = "MIMUX_CONFIG";
/// Covers the window's server checks, profile selection, and first catalog.
const STARTUP_TIMEOUT: Duration = Duration::from_secs(30);
const STARTUP_POLL_INTERVAL: Duration = Duration::from_millis(100);
/// Bounds the failure report read from a window that ended during startup.
const STARTUP_REPORT_BYTES_MAX: u64 = 64 * 1024;

/// Starts the port's window, returning once its settings bus answers or it ended without error,
/// as launching again does when the window already runs.
pub(super) async fn start(port: ConfiguredServerPort, configuration: &Path) -> Result<(), Error> {
    let program = find_program(
        std::env::current_exe().ok().as_deref(),
        std::env::var_os("PATH").as_deref(),
    )
    .ok_or_else(|| {
        Error::Unavailable(format!(
            "no `{PROGRAM_NAME}` executable is beside mimux or on PATH"
        ))
    })?;
    let mut child = tokio::process::Command::new(&program)
        .arg(format!("--port={port}"))
        .env(CONFIGURATION_VARIABLE, configuration)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .process_group(0)
        .spawn()
        .map_err(|error| {
            Error::Unavailable(format!("`{}` did not start: {error}", program.display()))
        })?;
    let deadline = Instant::now() + STARTUP_TIMEOUT;
    loop {
        if let Some(status) = child.try_wait().map_err(|error| {
            Error::Unexpected(format!("waiting for {PROGRAM_NAME} failed: {error}"))
        })? {
            return startup_result(status, &mut child).await;
        }
        match desktop::state(port).await {
            Ok(_) => return Ok(()),
            Err(DesktopRequestError::NotRunning) => {}
            Err(DesktopRequestError::Failed(error)) => {
                return Err(Error::Unavailable(format!("{error:#}")));
            }
        }
        if Instant::now() >= deadline {
            return Err(Error::Unavailable(format!(
                "{PROGRAM_NAME} did not answer within {} seconds",
                STARTUP_TIMEOUT.as_secs()
            )));
        }
        tokio::time::sleep(STARTUP_POLL_INTERVAL).await;
    }
}

async fn startup_result(status: ExitStatus, child: &mut Child) -> Result<(), Error> {
    if status.success() {
        return Ok(());
    }
    let mut report = String::new();
    if let Some(stderr) = child.stderr.take() {
        let _ = stderr
            .take(STARTUP_REPORT_BYTES_MAX)
            .read_to_string(&mut report)
            .await;
    }
    let report = report.trim();
    Err(Error::Unavailable(if report.is_empty() {
        format!("{PROGRAM_NAME} ended during startup ({status})")
    } else {
        report.to_owned()
    }))
}

/// The first executable `mimux-gui` in the directory of `executable`, the running `mimux`, then
/// in `path`'s directories. Relative directories, including the empty one that names the working
/// directory, are skipped.
fn find_program(executable: Option<&Path>, path: Option<&OsStr>) -> Option<PathBuf> {
    executable
        .and_then(Path::parent)
        .map(Path::to_path_buf)
        .into_iter()
        .chain(path.into_iter().flat_map(std::env::split_paths))
        .filter(|directory| directory.is_absolute())
        .map(|directory| directory.join(PROGRAM_NAME))
        .find(|candidate| is_executable(candidate))
}

fn is_executable(path: &Path) -> bool {
    std::fs::metadata(path)
        .is_ok_and(|metadata| metadata.is_file() && metadata.permissions().mode() & 0o111 != 0)
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    fn write_program(path: &Path, mode: u32) {
        fs::write(path, "#!/bin/sh\n").unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
    }

    #[test]
    fn the_search_prefers_the_executables_directory_and_skips_unexecutable_and_relative_entries() {
        let root = tempfile::tempdir().unwrap();
        let [beside, unexecutable, on_path] =
            ["beside", "unexecutable", "on-path"].map(|name| root.path().join(name));
        for directory in [&beside, &unexecutable, &on_path] {
            fs::create_dir(directory).unwrap();
        }
        write_program(&unexecutable.join(PROGRAM_NAME), 0o644);
        write_program(&on_path.join(PROGRAM_NAME), 0o755);
        let path = std::env::join_paths([
            Path::new("relative"),
            unexecutable.as_path(),
            on_path.as_path(),
        ])
        .unwrap();
        let mimux = beside.join("mimux");

        assert_eq!(
            find_program(Some(&mimux), Some(&path)),
            Some(on_path.join(PROGRAM_NAME))
        );
        write_program(&beside.join(PROGRAM_NAME), 0o755);
        assert_eq!(
            find_program(Some(&mimux), Some(&path)),
            Some(beside.join(PROGRAM_NAME))
        );
        assert_eq!(find_program(None, None), None);
    }
}
