//! What one read of `/proc` and the multiplexer found, before sampling turns it into usage.

use std::time::Duration;

use super::{MemoryBytes, MonitorTime, ProcessCommand, ProcessId};
use crate::{SessionName, system_settings::TerminalMultiplexer};

#[derive(Clone, Debug, PartialEq)]
pub struct ResourceReading {
    pub read_at: MonitorTime,
    /// Time since boot when the processes were read, which CPU shares are measured against.
    pub uptime: Duration,
    /// The kernel's clock ticks per second, which process CPU times count.
    pub ticks_per_second: u32,
    pub processes: Vec<ProcessReading>,
    pub multiplexer: MultiplexerLayout,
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

/// What asking the multiplexer the server drives for its server and sessions found.
#[derive(Clone, Debug, PartialEq)]
pub enum MultiplexerLayout {
    /// The server drives no multiplexer, or its multiplexer runs no server.
    Absent,
    Read(MultiplexerReading),
    /// The multiplexer did not answer in time or failed, so the reading holds none of its figures.
    Unread(TerminalMultiplexer),
}

impl MultiplexerLayout {
    #[must_use]
    pub const fn reading(&self) -> Option<&MultiplexerReading> {
        match self {
            Self::Read(reading) => Some(reading),
            Self::Absent | Self::Unread(_) => None,
        }
    }

    /// The multiplexer that did not answer.
    #[must_use]
    pub const fn unread(&self) -> Option<TerminalMultiplexer> {
        match self {
            Self::Unread(multiplexer) => Some(*multiplexer),
            Self::Absent | Self::Read(_) => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum MultiplexerReading {
    Tmux(TmuxReading),
    HerdrCore(HerdrCoreReading),
}

impl MultiplexerReading {
    /// tmux's server, or herdr-core's core.
    #[must_use]
    pub const fn server_pid(&self) -> ProcessId {
        match self {
            Self::Tmux(tmux) => tmux.server_pid,
            Self::HerdrCore(herdr_core) => herdr_core.core_pid,
        }
    }

    /// tmux's panes, or herdr-core's terminals, each with the process it started.
    #[must_use]
    pub fn panes(&self) -> &[PaneReading] {
        match self {
            Self::Tmux(tmux) => &tmux.panes,
            Self::HerdrCore(herdr_core) => &herdr_core.terminals,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct TmuxReading {
    pub server_pid: ProcessId,
    pub panes: Vec<PaneReading>,
    pub clients: Vec<TmuxClientReading>,
}

/// A tmux pane or herdr-core terminal of a session, and the process the multiplexer started in it.
#[derive(Clone, Debug, PartialEq)]
pub struct PaneReading {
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

/// herdr-core's core, which keeps every terminal's screen, its holders, which run the terminals'
/// programs, and its terminals that sessions name.
#[derive(Clone, Debug, PartialEq)]
pub struct HerdrCoreReading {
    pub core_pid: ProcessId,
    pub holder_pids: Vec<ProcessId>,
    pub terminals: Vec<PaneReading>,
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
