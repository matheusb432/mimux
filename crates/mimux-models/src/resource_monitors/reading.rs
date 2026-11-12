//! What one read of `/proc` and the tmux server found, before sampling turns it into usage.

use std::time::Duration;

use super::{MemoryBytes, MonitorTime, ProcessCommand, ProcessId};
use crate::SessionName;

#[derive(Clone, Debug, PartialEq)]
pub struct ResourceReading {
    pub read_at: MonitorTime,
    /// Time since boot when the processes were read, which CPU shares are measured against.
    pub uptime: Duration,
    /// The kernel's clock ticks per second, which process CPU times count.
    pub ticks_per_second: u32,
    pub processes: Vec<ProcessReading>,
    pub tmux: TmuxLayout,
    pub mimux_server_pid: ProcessId,
    pub system: SystemUsage,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ProcessReading {
    pub pid: ProcessId,
    /// Zero for a process without a parent.
    pub parent_pid: ProcessId,
    /// When it started, in clock ticks after boot; with `pid` it tells a process from a later
    /// one reusing its identifier.
    pub started_after_boot_ticks: u64,
    pub command: ProcessCommand,
    /// Its own user and system time.
    pub cpu_ticks: u64,
    /// The user and system time of the children it has waited for, and of theirs.
    pub reaped_children_cpu_ticks: u64,
    pub rss: MemoryBytes,
    pub threads: u32,
}

/// What asking the tmux server for its panes and clients found.
#[derive(Clone, Debug, PartialEq)]
pub enum TmuxLayout {
    /// No tmux server runs, or the server drives another multiplexer.
    Absent,
    Read(TmuxReading),
    /// tmux did not answer in time or failed, so the reading holds no tmux figures.
    Unread,
}

impl TmuxLayout {
    #[must_use]
    pub const fn reading(&self) -> Option<&TmuxReading> {
        match self {
            Self::Read(reading) => Some(reading),
            Self::Absent | Self::Unread => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct TmuxReading {
    pub server_pid: ProcessId,
    pub panes: Vec<TmuxPaneReading>,
    pub clients: Vec<TmuxClientReading>,
}

/// A pane and the process tmux started in it.
#[derive(Clone, Debug, PartialEq)]
pub struct TmuxPaneReading {
    pub session: SessionName,
    pub pid: ProcessId,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TmuxClientReading {
    pub pid: ProcessId,
    /// Absent while the client is attached to no session.
    pub session: Option<SessionName>,
    /// Control-mode clients, such as mimux's activity observers, draw nothing.
    pub control: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SystemUsage {
    pub cpu_count: u32,
    pub load_average: LoadAverage,
    pub memory_total: MemoryBytes,
    pub memory_available: MemoryBytes,
}

/// The kernel's 1-, 5-, and 15-minute load averages.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LoadAverage {
    pub one_minute: f32,
    pub five_minutes: f32,
    pub fifteen_minutes: f32,
}
