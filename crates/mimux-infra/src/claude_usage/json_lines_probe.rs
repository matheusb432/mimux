//! Runs a harness's own executable as a usage probe: requests go to its input as JSON lines,
//! and its output is read until a line answers, within a time bound, after which it is left to
//! exit or killed.

use std::{
    ffi::OsStr,
    path::{Path, PathBuf},
    time::Duration,
};

use tokio::io::{AsyncBufReadExt as _, AsyncReadExt as _, AsyncWriteExt as _, BufReader};

use crate::child_process_log::{ChildExit, ChildProcessLog, ChildProcessVerbosity};

const EXIT_DURATION_MAX: Duration = Duration::from_secs(5);
/// Far more than the answers a probe reads; it reads no more of a runaway stream.
const OUTPUT_BYTES_MAX: u64 = 8 * 1024 * 1024;

/// Why a probe gave no answer.
#[derive(Debug)]
pub(super) enum ProbeEnd {
    Unstarted(std::io::Error),
    TimedOut,
    /// It closed its input or output, or wrote past its output bound, without answering.
    Exited,
}

/// The first executable `name` on `path`, else the first of `installed` that is executable.
pub(crate) fn find_executable(
    name: &str,
    path: Option<&OsStr>,
    installed: impl IntoIterator<Item = PathBuf>,
) -> Option<PathBuf> {
    path.into_iter()
        .flat_map(std::env::split_paths)
        .map(|directory| directory.join(name))
        .chain(installed)
        .find(|candidate| is_executable(candidate))
}

fn is_executable(path: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        path.metadata()
            .is_ok_and(|metadata| metadata.is_file() && metadata.permissions().mode() & 0o111 != 0)
    }
    #[cfg(not(unix))]
    {
        path.is_file()
    }
}

/// Starts `command`, writes each of `requests` as a line, and returns what `answer` makes of
/// the first output line it recognizes, within `answer_duration_max`.
pub(super) async fn run_probe<T>(
    mut command: tokio::process::Command,
    requests: &[serde_json::Value],
    answer: impl FnMut(&str) -> Option<T>,
    answer_duration_max: Duration,
) -> Result<T, ProbeEnd> {
    let log = ChildProcessLog::for_tokio_command(&command, ChildProcessVerbosity::Debug);
    let mut child = command
        .spawn()
        .inspect_err(|error| log.spawn_failed(error))
        .map_err(ProbeEnd::Unstarted)?;
    let pid = child.id();
    log.spawned(pid);
    let answered =
        tokio::time::timeout(answer_duration_max, exchange(&mut child, requests, answer))
            .await
            .unwrap_or(Err(ProbeEnd::TimedOut));
    drop(child.stdin.take());
    if let Ok(Ok(status)) = tokio::time::timeout(EXIT_DURATION_MAX, child.wait()).await {
        log.exited(pid, &ChildExit::from(status));
    } else {
        log.signaled(pid, "SIGKILL");
        let _ = child.kill().await;
    }
    answered
}

async fn exchange<T>(
    child: &mut tokio::process::Child,
    requests: &[serde_json::Value],
    mut answer: impl FnMut(&str) -> Option<T>,
) -> Result<T, ProbeEnd> {
    let stdout = child.stdout.take().ok_or(ProbeEnd::Exited)?;
    let stdin = child.stdin.as_mut().ok_or(ProbeEnd::Exited)?;
    for request in requests {
        stdin
            .write_all(format!("{request}\n").as_bytes())
            .await
            .map_err(|_| ProbeEnd::Exited)?;
    }
    stdin.flush().await.map_err(|_| ProbeEnd::Exited)?;
    let mut output = BufReader::new(stdout.take(OUTPUT_BYTES_MAX));
    let mut line = Vec::new();
    loop {
        line.clear();
        if output.read_until(b'\n', &mut line).await.unwrap_or(0) == 0 {
            return Err(ProbeEnd::Exited);
        }
        // A line that is not UTF-8, such as a runtime's warning, passes by like any other.
        if let Ok(text) = std::str::from_utf8(&line)
            && let Some(answered) = answer(text.trim_end())
        {
            return Ok(answered);
        }
    }
}
