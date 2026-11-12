//! Resource monitor adapters: the Linux `/proc` reader and the recording files.

mod directory_lock;
mod proc_files;
mod recording_files;

use std::{
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};

use anyhow::Context as _;
pub use directory_lock::OpenResourceMonitorStoreError;
use mimux_application::ports::{ResourceReadError, ResourceReader};
use mimux_models::resource_monitors::{
    MonitorTime, ProcessId, ResourceMonitorId,
    reading::{ResourceReading, SystemUsage, TmuxLayout},
};
pub use recording_files::JsonlResourceMonitorStore;

use crate::tmux::Tmux;

/// Reads `/proc` and, when the server drives tmux, the tmux server's panes and clients.
#[derive(Clone, Debug)]
pub struct ProcResourceReader {
    tmux: Option<Tmux>,
    proc_root: PathBuf,
    mimux_server_pid: ProcessId,
}

impl ProcResourceReader {
    /// Attributes usage to `tmux`'s sessions, and to this process as mimux-server.
    #[must_use]
    pub fn new(tmux: Option<Tmux>) -> Self {
        Self {
            tmux,
            proc_root: PathBuf::from("/proc"),
            mimux_server_pid: ProcessId::new(std::process::id()),
        }
    }
}

/// A fresh recording identity from random bits.
pub fn random_resource_monitor_id() -> anyhow::Result<ResourceMonitorId> {
    let mut bytes = [0; 4];
    getrandom::fill(&mut bytes).context("generating a resource monitor ID")?;
    Ok(ResourceMonitorId::from_bits(u32::from_be_bytes(bytes)))
}

/// The current wall-clock time as resource monitors record it.
#[must_use]
pub fn monitor_time_now() -> MonitorTime {
    let micros = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| {
            i64::try_from(elapsed.as_micros()).unwrap_or(i64::MAX)
        });
    MonitorTime::from_unix_micros(micros)
}

impl ResourceReader for ProcResourceReader {
    async fn read_resources(&self) -> Result<ResourceReading, ResourceReadError> {
        let Some(kernel) = proc_files::KernelConstants::read() else {
            return Err(ResourceReadError::Unsupported);
        };
        // Listing panes first lets the process scan find every pane's process.
        let tmux = match &self.tmux {
            Some(tmux) => match tmux.read_resource_layout().await {
                Ok(Some(layout)) => TmuxLayout::Read(layout),
                Ok(None) => TmuxLayout::Absent,
                // The tmux run's own log records its failure; the reading keeps the rest.
                Err(error) => {
                    tracing::debug!(
                        error = format!("{:#}", anyhow::Error::new(error)),
                        "this resource reading holds no tmux figures"
                    );
                    TmuxLayout::Unread
                }
            },
            None => TmuxLayout::Absent,
        };
        let read_at = monitor_time_now();
        let proc_root = self.proc_root.clone();
        let files = tokio::task::spawn_blocking(move || proc_files::read(&proc_root, kernel))
            .await
            .map_err(|error| ResourceReadError::Failed(error.into()))?
            .map_err(ResourceReadError::Failed)?;
        Ok(ResourceReading {
            read_at,
            uptime: files.uptime,
            ticks_per_second: kernel.ticks_per_second,
            processes: files.processes,
            tmux,
            mimux_server_pid: self.mimux_server_pid,
            system: SystemUsage {
                cpu_count: kernel.cpu_count,
                load_average: files.load_average,
                memory_total: files.memory_total,
                memory_available: files.memory_available,
            },
        })
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_tmux_that_does_not_answer_leaves_the_rest_of_the_reading() {
        // The stub never answers, so the run times out before any socket matters.
        let (_fixture, executable) =
            crate::multiplexer::tests::fixture_executable("tmux", "sleep 2");
        let reading = ProcResourceReader::new(Some(Tmux::at(executable)))
            .read_resources()
            .await
            .unwrap();
        assert_eq!(reading.tmux, TmuxLayout::Unread);
        assert!(
            reading
                .processes
                .iter()
                .any(|process| process.pid == reading.mimux_server_pid)
        );
        assert!(reading.system.cpu_count > 0);
    }
}
