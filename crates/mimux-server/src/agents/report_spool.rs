//! Replays the reports `mimux agents report` spooled while this server was down or slow: before
//! it serves, once it listens, and whenever a later check finds them.

use std::{
    fs::File,
    io::{self, Read as _},
    path::{Path, PathBuf},
    time::Duration,
};

use mimux_wire::agents::{
    AgentReportRequest,
    report_spool::{
        AGENT_REPORT_SPOOL_BYTES_MAX, AGENT_REPORT_SPOOL_RECORD_BYTES_MAX, decode_spooled_reports,
    },
};
use tokio_util::sync::CancellationToken;

use super::AgentMonitor;

/// Joins the spool's name and a set-aside spool's sequence number.
const SPOOL_ASIDE_INFIX: &str = ".replaying-";
/// How often a running server looks for reports spooled while it was too slow to take them.
const SPOOL_CHECK_INTERVAL: Duration = Duration::from_secs(15);

impl AgentMonitor {
    /// Replays the spool now, as a server does once it listens, then whenever a check finds one,
    /// until cancelled. A replay cut short leaves its spool set aside for the next.
    pub(crate) async fn replay_spool_until(&self, cancellation: &CancellationToken) {
        tokio::select! {
            () = cancellation.cancelled() => {}
            () = self.replay_spool_every(SPOOL_CHECK_INTERVAL) => {}
        }
    }

    /// Replays the spool now, then whenever a check each `interval` finds one, until dropped.
    async fn replay_spool_every(&self, interval: Duration) {
        if self.0.report_spool.is_none() {
            return std::future::pending().await;
        }
        let mut checks = tokio::time::interval(interval);
        checks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            checks.tick().await;
            self.replay_spool().await;
        }
    }

    /// Renames the spool aside, after every spool a replay set aside before, and applies the
    /// reports of each through the live report path, oldest spool first and in the order they
    /// happened, removing it once applied. A spool set aside that cannot be read stays for the
    /// next replay. A report applied before as well changes nothing, since the registry orders
    /// reports by their time.
    pub(crate) async fn replay_spool(&self) {
        let Some(spool) = self.0.report_spool.clone() else {
            return;
        };
        let asides = match tokio::task::spawn_blocking(move || set_aside(&spool)).await {
            Ok(Ok(asides)) => asides,
            Ok(Err(error)) => {
                tracing::warn!(%error, "finding the agent report spools failed");
                return;
            }
            Err(error) => {
                tracing::warn!(%error, "finding the agent report spools stopped");
                return;
            }
        };
        for aside in asides {
            let read = tokio::task::spawn_blocking({
                let aside = aside.clone();
                move || read_aside(&aside)
            })
            .await;
            match read {
                Ok(Ok(Some(reports))) => self.replay(reports, &aside).await,
                Ok(Ok(None)) => {}
                Ok(Err(error)) => tracing::warn!(
                    %error,
                    spool = %aside.display(),
                    "reading an agent report spool failed; it stays for the next replay"
                ),
                Err(error) => tracing::warn!(%error, "reading an agent report spool stopped"),
            }
        }
    }

    /// Applies the reports of the spool set aside at `aside`, then removes it.
    async fn replay(&self, reports: Vec<AgentReportRequest>, aside: &Path) {
        let replayed = reports.len();
        for request in reports {
            if let Err(error) = self.report(request).await {
                tracing::debug!(%error, "a spooled agent report does not apply here");
            }
        }
        if let Err(error) = tokio::fs::remove_file(aside).await {
            tracing::warn!(
                %error,
                spool = %aside.display(),
                "removing the replayed agent report spool failed"
            );
        }
        tracing::info!(replayed, "replayed spooled agent reports");
    }
}

/// Where the spool is set aside as the spool numbered `sequence`.
fn aside_path(spool: &Path, sequence: u64) -> PathBuf {
    let mut path = spool.as_os_str().to_owned();
    path.push(format!("{SPOOL_ASIDE_INFIX}{sequence}"));
    path.into()
}

/// The spools set aside beside `spool` that are still there, by their sequence numbers.
fn set_aside_spools(spool: &Path) -> io::Result<Vec<(u64, PathBuf)>> {
    let (Some(directory), Some(name)) = (spool.parent(), spool.file_name()) else {
        return Ok(Vec::new());
    };
    let prefix = format!("{}{SPOOL_ASIDE_INFIX}", name.to_string_lossy());
    let entries = match std::fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error),
    };
    let mut spools = Vec::new();
    for entry in entries {
        let entry = entry?;
        let sequence = entry
            .file_name()
            .to_str()
            .and_then(|name| name.strip_prefix(&prefix))
            .and_then(|sequence| sequence.parse::<u64>().ok());
        if let Some(sequence) = sequence {
            spools.push((sequence, entry.path()));
        }
    }
    spools.sort_unstable_by_key(|(sequence, _)| *sequence);
    Ok(spools)
}

/// Renames the spool aside after every spool set aside before, so it replaces none, and lists
/// them all, oldest first. Only this server's replays rename spools aside, one at a time.
fn set_aside(spool: &Path) -> io::Result<Vec<PathBuf>> {
    let mut spools = set_aside_spools(spool)?;
    let sequence = spools
        .last()
        .map_or(0, |(sequence, _)| sequence.saturating_add(1));
    let aside = aside_path(spool, sequence);
    match std::fs::rename(spool, &aside) {
        Ok(()) => spools.push((sequence, aside)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => tracing::warn!(
            %error,
            spool = %spool.display(),
            "setting the agent report spool aside failed"
        ),
    }
    Ok(spools.into_iter().map(|(_, path)| path).collect())
}

/// Reads the spool set aside at `aside` once every append that opened it before it was set aside
/// finished, or `None` when there is none.
fn read_aside(aside: &Path) -> io::Result<Option<Vec<AgentReportRequest>>> {
    let file = match File::open(aside) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    file.lock()?;
    let record_bytes_max = u64::try_from(AGENT_REPORT_SPOOL_RECORD_BYTES_MAX).unwrap_or(u64::MAX);
    let bytes_max = AGENT_REPORT_SPOOL_BYTES_MAX.saturating_add(record_bytes_max);
    let mut bytes = Vec::new();
    (&file).take(bytes_max).read_to_end(&mut bytes)?;
    let mut decoded = decode_spooled_reports(&bytes);
    if decoded.undecodable > 0 || decoded.torn_bytes > 0 {
        tracing::warn!(
            undecodable = decoded.undecodable,
            torn_bytes = decoded.torn_bytes,
            "skipping unreadable spooled agent reports"
        );
    }
    decoded
        .reports
        .sort_by_key(|request| request.report.observed_at);
    Ok(Some(decoded.reports))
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
    use mimux_wire::agents::report_spool::encode_spooled_report;

    use super::*;
    use crate::agents::persistence::tests::{holds_soon, stored_monitor};

    fn spooled(at: i64) -> Vec<u8> {
        encode_spooled_report(&AgentReportRequest {
            tmux_socket_path: "/tmp/tmux-1000/default".to_owned(),
            report: AgentReport {
                thread: AgentThreadKey {
                    harness: AgentHarness::ClaudeCode,
                    conversation: AgentConversationId::try_new("main".to_owned()).unwrap(),
                },
                pane: TerminalPaneId::new(3),
                observed_at: AgentTime::from_unix_micros(at),
                tasks: AgentTaskIds::default(),
                claude_home: None,
                working_directory: None,
                event: AgentEvent::PromptSubmitted,
            },
        })
        .unwrap()
    }

    fn files(directory: &Path) -> Vec<String> {
        let mut names: Vec<_> = std::fs::read_dir(directory)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .filter(|name| name.starts_with("agent-reports.spool"))
            .collect();
        names.sort();
        names
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_spool_set_aside_that_cannot_be_read_stays_for_a_later_replay() {
        use std::os::unix::fs::PermissionsExt as _;

        let directory = tempfile::tempdir().unwrap();
        let (monitor, db, _) = stored_monitor(directory.path()).await;
        let spool = directory.path().join("agent-reports.spool");
        let leftover = aside_path(&spool, 0);
        std::fs::write(&leftover, spooled(1)).unwrap();
        let unreadable = std::fs::Permissions::from_mode(0o000);
        std::fs::set_permissions(&leftover, unreadable).unwrap();
        std::fs::write(&spool, spooled(2)).unwrap();

        monitor.replay_spool().await;
        let readable = std::fs::Permissions::from_mode(0o600);
        std::fs::set_permissions(&leftover, readable).unwrap();
        assert_eq!(std::fs::read(&leftover).unwrap(), spooled(1));
        assert!(!spool.exists());

        monitor.replay_spool().await;
        assert_eq!(files(directory.path()), Vec::<String>::new());
        db.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn a_running_server_replays_a_spool_that_appears_by_its_next_check() {
        let directory = tempfile::tempdir().unwrap();
        let (monitor, db, _) = stored_monitor(directory.path()).await;
        let checker = monitor.clone();
        let checking =
            tokio::spawn(
                async move { checker.replay_spool_every(Duration::from_millis(50)).await },
            );
        tokio::time::sleep(Duration::from_millis(100)).await;
        std::fs::write(directory.path().join("agent-reports.spool"), spooled(1)).unwrap();

        assert!(
            holds_soon(|| files(directory.path()).is_empty()).await,
            "the spool was not replayed"
        );
        checking.abort();
        db.shutdown().await.unwrap();
    }
}
