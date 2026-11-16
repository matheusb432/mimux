//! Appends the reports a down or slow server did not take to the spool it replays when it starts.

use std::{
    fs::{File, OpenOptions, TryLockError},
    io::{self, Write as _},
    path::Path,
    time::{Duration, Instant},
};

use mimux_wire::agents::{
    AgentReportRequest,
    report_spool::{AGENT_REPORT_SPOOL_BYTES_MAX, SpooledReportTooLarge, encode_spooled_report},
};
use thiserror::Error;

/// Bounds the wait for a server that is reading the spool, which holds its lock only that long.
const SPOOL_LOCK_WAIT_MAX: Duration = Duration::from_secs(1);
const SPOOL_LOCK_RETRY: Duration = Duration::from_millis(10);
/// Bounds the reopenings when a server renames the spool aside between opening and locking it.
const SPOOL_OPENINGS_MAX: usize = 4;

#[derive(Debug, Error)]
pub(super) enum SpoolError {
    #[error("the report spool at {} is full, so the report was dropped", path.display())]
    Full { path: std::path::PathBuf },
    #[error(transparent)]
    TooLarge(#[from] SpooledReportTooLarge),
    #[error("the report spool at {} is busy", path.display())]
    Busy { path: std::path::PathBuf },
    #[error("appending to the report spool at {} failed: {source}", path.display())]
    Io {
        path: std::path::PathBuf,
        #[source]
        source: io::Error,
    },
}

/// Appends `reports` in order as one write, while holding the spool's lock, which a replaying
/// server takes before it reads the spool it renamed aside.
pub(super) fn append(path: &Path, reports: &[AgentReportRequest]) -> Result<(), SpoolError> {
    let mut records = Vec::new();
    for report in reports {
        records.extend(encode_spooled_report(report)?);
    }
    let failed = |source| SpoolError::Io {
        path: path.to_owned(),
        source,
    };
    for _ in 0..SPOOL_OPENINGS_MAX {
        let mut file = OpenOptions::new()
            .append(true)
            .create(true)
            .open(path)
            .map_err(failed)?;
        lock(&file, path)?;
        if !names(&file, path).map_err(failed)? {
            continue;
        }
        let length = file.metadata().map_err(failed)?.len();
        let records_length = u64::try_from(records.len()).unwrap_or(u64::MAX);
        if length.saturating_add(records_length) > AGENT_REPORT_SPOOL_BYTES_MAX {
            return Err(SpoolError::Full {
                path: path.to_owned(),
            });
        }
        return file.write_all(&records).map_err(failed);
    }
    Err(SpoolError::Busy {
        path: path.to_owned(),
    })
}

fn lock(file: &File, path: &Path) -> Result<(), SpoolError> {
    let deadline = Instant::now() + SPOOL_LOCK_WAIT_MAX;
    loop {
        match file.try_lock() {
            Ok(()) => return Ok(()),
            Err(TryLockError::WouldBlock) if Instant::now() < deadline => {
                std::thread::sleep(SPOOL_LOCK_RETRY);
            }
            Err(TryLockError::WouldBlock) => {
                return Err(SpoolError::Busy {
                    path: path.to_owned(),
                });
            }
            Err(TryLockError::Error(source)) => {
                return Err(SpoolError::Io {
                    path: path.to_owned(),
                    source,
                });
            }
        }
    }
}

/// Whether `path` still names the open `file`, rather than a server having renamed it aside.
#[cfg(unix)]
fn names(file: &File, path: &Path) -> io::Result<bool> {
    use std::os::unix::fs::MetadataExt as _;

    let open = file.metadata()?;
    match std::fs::metadata(path) {
        Ok(named) => Ok(named.dev() == open.dev() && named.ino() == open.ino()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    }
}

/// Windows refuses to rename a file another process holds open, so the path still names it.
#[cfg(not(unix))]
fn names(_file: &File, _path: &Path) -> io::Result<bool> {
    Ok(true)
}

#[cfg(test)]
mod tests {
    use mimux_models::{
        agents::{
            AgentConversationId, AgentEvent, AgentHarness, AgentReport, AgentTaskIds,
            AgentThreadKey, AgentTime,
        },
        terminal_activity::TerminalPaneId,
    };
    use mimux_wire::agents::{
        report_spool::decode_spooled_reports, session_environment::AgentReportPanes,
    };

    use super::*;

    fn request(at: i64) -> AgentReportRequest {
        AgentReport {
            thread: AgentThreadKey {
                harness: AgentHarness::Codex,
                conversation: AgentConversationId::try_new("main".to_owned()).unwrap(),
            },
            pane: AgentReportPanes::tmux(
                "/tmp/tmux-1000/default".to_owned(),
                TerminalPaneId::new(3),
            ),
            observed_at: AgentTime::from_unix_micros(at),
            tasks: AgentTaskIds::default(),
            claude_home: None,
            working_directory: None,
            event: AgentEvent::PromptSubmitted,
        }
    }

    #[test]
    fn reports_append_in_order_until_the_spool_is_full() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("agent-reports.spool");
        append(&path, &[request(1), request(2)]).unwrap();
        append(&path, &[request(3)]).unwrap();
        let spooled = decode_spooled_reports(&std::fs::read(&path).unwrap());
        assert_eq!(spooled.reports, [request(1), request(2), request(3)]);

        let filler = vec![0; usize::try_from(AGENT_REPORT_SPOOL_BYTES_MAX).unwrap()];
        std::fs::write(&path, filler).unwrap();
        assert!(matches!(
            append(&path, &[request(4)]),
            Err(SpoolError::Full { .. })
        ));
    }

    #[cfg(unix)]
    #[test]
    fn a_spool_renamed_aside_before_its_lock_is_reopened_under_its_name() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("agent-reports.spool");
        let aside = directory.path().join("agent-reports.spool.replaying");
        let open = OpenOptions::new()
            .append(true)
            .create(true)
            .open(&path)
            .unwrap();
        std::fs::rename(&path, &aside).unwrap();
        assert!(!names(&open, &path).unwrap());
        append(&path, &[request(1)]).unwrap();
        assert_eq!(
            decode_spooled_reports(&std::fs::read(&path).unwrap()).reports,
            [request(1)]
        );
        assert_eq!(std::fs::metadata(&aside).unwrap().len(), 0);
    }
}
