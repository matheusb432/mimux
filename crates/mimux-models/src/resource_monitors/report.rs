//! What a recording's samples add up to, with observations drawn from explicit thresholds, and
//! the compact text agents read it as.

use std::{
    collections::HashMap,
    fmt::{self, Display, Formatter},
    time::Duration,
};

use thiserror::Error;

use super::{
    CompactDuration, CpuPercent, HERDR_CORE_HOLDERS_NAME, MemoryBytes, MemoryChange, MonitorTime,
    ProcessCommand, ProcessId, ResourceMonitor, multiplexer_server_name, plural,
    sample::{MultiplexerCompanions, ProcessGroupUsage, ResourceSample},
    traffic::{TrafficSummary, write_clients},
};
use crate::{SessionName, system_settings::TerminalMultiplexer};

const REPORT_PROCESSES_PER_SESSION_MAX: usize = 3;
const REPORT_PROCESSES_BY_CPU_MAX: usize = 2;
const OBSERVATIONS_MAX: usize = 16;
const BUSY_PROCESS_OBSERVATIONS_MAX: usize = 4;

/// Growth, steady CPU, and idleness need this much coverage and this many CPU shares.
const OBSERVED_COVERAGE_MIN: Duration = Duration::from_mins(5);
const OBSERVED_CPU_SHARES_MIN: usize = 3;
/// Memory grew when it rose by this share of its first reading and by the subject's minimum.
const MEMORY_GROWTH_PERCENT_MIN: u64 = 25;
/// Also holds for herdr-core's holders.
const MULTIPLEXER_SERVER_MEMORY_GROWTH_MIN: MemoryBytes = MemoryBytes::new(32 * 1024 * 1024);
const MIMUX_MEMORY_GROWTH_MIN: MemoryBytes = MemoryBytes::new(64 * 1024 * 1024);
const SESSION_MEMORY_GROWTH_MIN: MemoryBytes = MemoryBytes::new(256 * 1024 * 1024);
/// A median CPU share at or above these keeps CPUs steadily busy.
/// Also holds for herdr-core's holders.
const MULTIPLEXER_SERVER_STEADY_CPU_MIN: CpuPercent = CpuPercent(5.0);
const MIMUX_STEADY_CPU_MIN: CpuPercent = CpuPercent(10.0);
const SESSION_STEADY_CPU_MIN: CpuPercent = CpuPercent(50.0);
/// A process is busy when it is listed in at least half the samples, averaging this much.
const BUSY_PROCESS_CPU_MIN: CpuPercent = CpuPercent(50.0);
/// A session is idle when its 95th percentile CPU share stays below this.
const IDLE_SESSION_CPU_P95_MAX: CpuPercent = CpuPercent(5.0);
const IDLE_SESSION_MEMORY_MIN: MemoryBytes = MemoryBytes::GIB;
/// Sessions that no client drew throughout are worth a note from this many on.
const DETACHED_SESSIONS_MIN: u32 = 5;
const MEMORY_AVAILABLE_PERCENT_MIN: u64 = 10;

/// How many sessions a report or snapshot shows by CPU and by memory: 1 to 32.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ReportTopCount(usize);

impl ReportTopCount {
    pub const DEFAULT: Self = Self(8);
    pub const MAX: u32 = 32;

    pub fn try_new(count: u32) -> Result<Self, ReportTopCountError> {
        if (1..=Self::MAX).contains(&count) {
            usize::try_from(count)
                .map(Self)
                .map_err(|_| ReportTopCountError)
        } else {
            Err(ReportTopCountError)
        }
    }

    #[must_use]
    pub const fn get(self) -> usize {
        self.0
    }
}

impl Default for ReportTopCount {
    fn default() -> Self {
        Self::DEFAULT
    }
}

#[derive(Clone, Copy, Debug, Error, Eq, PartialEq)]
#[error("a report shows 1 to 32 sessions")]
pub struct ReportTopCountError;

#[derive(Clone, Debug, PartialEq)]
pub struct ResourceReport {
    pub monitor: ResourceMonitor,
    pub coverage: ReportCoverage,
    pub multiplexer_server: Option<MultiplexerServerSummary>,
    /// Every session any sample held.
    pub session_count: u32,
    /// The busiest and largest sessions, busiest first.
    pub sessions: Vec<SessionSummary>,
    pub mimux_server: Option<ProcessGroupSummary>,
    pub mimux_gui: Option<ProcessGroupSummary>,
    pub system: Option<SystemSummary>,
    /// Absent when no sample measured traffic.
    pub traffic: Option<TrafficSummary>,
    pub observations: Vec<ResourceObservation>,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct ReportCoverage {
    pub first_sample_at: Option<MonitorTime>,
    pub last_sample_at: Option<MonitorTime>,
    pub sample_count: u32,
    /// Pauses longer than two intervals, as while the server was down.
    pub gap_count: u32,
    pub gap_total: Duration,
}

impl ReportCoverage {
    #[must_use]
    pub fn covered(self) -> Duration {
        match (self.first_sample_at, self.last_sample_at) {
            (Some(first), Some(last)) => last.saturating_duration_since(first),
            _ => Duration::ZERO,
        }
    }
}

/// CPU shares across the samples that measured one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CpuSummary {
    pub average: CpuPercent,
    pub median: CpuPercent,
    pub p95: CpuPercent,
    pub max: CpuPercent,
    pub samples: u32,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MemorySummary {
    pub first: MemoryBytes,
    pub last: MemoryBytes,
    pub max: MemoryBytes,
}

impl MemorySummary {
    #[must_use]
    pub fn growth(self) -> MemoryChange {
        self.last.change_since(self.first)
    }
}

/// tmux's server or herdr-core's core across the samples that found one.
#[derive(Clone, Debug, PartialEq)]
pub struct MultiplexerServerSummary {
    /// The last server's.
    pub multiplexer: TerminalMultiplexer,
    /// The last server's.
    pub pid: ProcessId,
    pub restarts: u32,
    pub cpu: Option<CpuSummary>,
    pub rss: MemorySummary,
    pub threads_max: u32,
    /// tmux's clients drawing a session; absent without a tmux sample.
    pub clients: Option<CountSummary>,
    pub sessions_last: u32,
    pub sessions_max: u32,
    /// herdr-core's holders across the samples that found one.
    pub holders: Option<ProcessGroupSummary>,
}

/// A count's last and largest values across the samples that held it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CountSummary {
    pub last: u32,
    pub max: u32,
}

impl CountSummary {
    fn push(summary: &mut Option<Self>, value: u32) {
        let summary = summary.get_or_insert(Self {
            last: value,
            max: value,
        });
        summary.last = value;
        summary.max = summary.max.max(value);
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct SessionSummary {
    pub name: SessionName,
    pub samples: u32,
    pub cpu: Option<CpuSummary>,
    pub rss: MemorySummary,
    pub processes_last: u32,
    pub processes_max: u32,
    /// Clients drawing it, absent without a sample that counted them, as under herdr-core.
    pub clients: Option<CountSummary>,
    /// The busiest and largest processes its samples listed.
    pub top_processes: Vec<ProcessSummary>,
}

/// A process across the samples that listed it among its session's top processes.
#[derive(Clone, Debug, PartialEq)]
pub struct ProcessSummary {
    pub pid: ProcessId,
    pub command: ProcessCommand,
    pub samples: u32,
    pub cpu_average: Option<CpuPercent>,
    pub cpu_max: Option<CpuPercent>,
    pub rss_last: MemoryBytes,
    pub rss_max: MemoryBytes,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ProcessGroupSummary {
    pub samples: u32,
    pub cpu: Option<CpuSummary>,
    pub rss: MemorySummary,
    pub processes_last: u32,
    pub processes_max: u32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SystemSummary {
    pub cpu_count: u32,
    /// Of the 1-minute load average.
    pub load_average_mean: f32,
    pub load_average_max: f32,
    pub memory_total: MemoryBytes,
    pub memory_available_min: MemoryBytes,
    pub memory_available_last: MemoryBytes,
}

/// What a report singles out as worth a closer look.
#[derive(Clone, Debug, PartialEq)]
pub enum ResourceObservation {
    LowMemoryAvailable {
        min: MemoryBytes,
        total: MemoryBytes,
    },
    HighLoad {
        mean: f32,
        cpu_count: u32,
    },
    SteadyCpu {
        subject: ObservationSubject,
        median: CpuPercent,
    },
    BusyProcess {
        session: SessionName,
        command: ProcessCommand,
        pid: ProcessId,
        average: CpuPercent,
        samples: u32,
    },
    MemoryGrew {
        subject: ObservationSubject,
        growth: MemoryChange,
        percent: u64,
    },
    IdleSessionMemory {
        session: SessionName,
        rss: MemoryBytes,
        clients: Option<u32>,
        largest: Option<(ProcessCommand, MemoryBytes)>,
    },
    DetachedSessions {
        count: u32,
        rss: MemoryBytes,
    },
    MultiplexerServerRestarted {
        multiplexer: TerminalMultiplexer,
        restarts: u32,
    },
    SamplingGaps {
        count: u32,
        total: Duration,
    },
    SessionsOmitted {
        samples: u32,
    },
    /// The multiplexer is the last one that did not answer.
    MultiplexerUnread {
        multiplexer: TerminalMultiplexer,
        samples: u32,
    },
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ObservationSubject {
    MultiplexerServer(TerminalMultiplexer),
    HerdrCoreHolders,
    Session(SessionName),
    MimuxServer,
    MimuxGui,
}

impl Display for ObservationSubject {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::MultiplexerServer(multiplexer) => {
                write!(formatter, "the {}", multiplexer_server_name(*multiplexer))
            }
            Self::HerdrCoreHolders => write!(formatter, "the {HERDR_CORE_HOLDERS_NAME}"),
            Self::Session(name) => write!(formatter, "session {name}"),
            Self::MimuxServer => formatter.write_str("mimux-server"),
            Self::MimuxGui => formatter.write_str("mimux-gui"),
        }
    }
}

impl Display for ResourceObservation {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::LowMemoryAvailable { min, total } => write!(
                formatter,
                "available memory fell to {min} of {total} ({}%)",
                percent_of(*min, *total)
            ),
            Self::HighLoad { mean, cpu_count } => write!(
                formatter,
                "the 1-minute load averaged {mean:.1} on {cpu_count} CPUs"
            ),
            Self::SteadyCpu { subject, median } => {
                write!(formatter, "{subject} kept CPUs busy: median {median}")
            }
            Self::BusyProcess {
                session,
                command,
                pid,
                average,
                samples,
            } => write!(
                formatter,
                "{command} (pid {pid}) in session {session} averaged {average} CPU over {samples} {}",
                plural(*samples, "sample", "samples")
            ),
            Self::MemoryGrew {
                subject,
                growth,
                percent,
            } => {
                let possessive = match subject {
                    ObservationSubject::HerdrCoreHolders => "'",
                    _ => "'s",
                };
                write!(
                    formatter,
                    "{subject}{possessive} memory grew {growth} (+{percent}%)"
                )
            }
            Self::IdleSessionMemory {
                session,
                rss,
                clients,
                largest,
            } => {
                write!(formatter, "idle session {session} holds {rss}")?;
                if let Some(clients) = clients {
                    write!(
                        formatter,
                        " with {clients} {}",
                        plural(*clients, "client", "clients")
                    )?;
                }
                if let Some((command, rss)) = largest {
                    write!(formatter, "; largest {command} {rss}")?;
                }
                Ok(())
            }
            Self::DetachedSessions { count, rss } => write!(
                formatter,
                "{count} sessions had no client throughout, holding {rss}"
            ),
            Self::MultiplexerServerRestarted {
                multiplexer,
                restarts,
            } => write!(
                formatter,
                "the {} restarted {restarts} {}; its memory figures span servers",
                multiplexer_server_name(*multiplexer),
                plural(*restarts, "time", "times")
            ),
            Self::SamplingGaps { count, total } => write!(
                formatter,
                "sampling paused {count} {} for {} in total, as while the server was down; CPU shares resume one sample later",
                plural(*count, "time", "times"),
                CompactDuration(*total)
            ),
            Self::SessionsOmitted { samples } => write!(
                formatter,
                "{samples} {} kept only the {} busiest and largest sessions",
                plural(*samples, "sample", "samples"),
                super::sample::SESSIONS_PER_SAMPLE_MAX
            ),
            Self::MultiplexerUnread {
                multiplexer,
                samples,
            } => write!(
                formatter,
                "{} and session figures are missing from {samples} {}, as {} did not answer",
                multiplexer_server_name(*multiplexer),
                plural(*samples, "sample", "samples"),
                multiplexer.as_str()
            ),
        }
    }
}

impl ResourceReport {
    /// Reports on `samples` of `monitor`, showing `top` sessions by CPU and by memory.
    #[must_use]
    pub fn new(monitor: ResourceMonitor, samples: &[ResourceSample], top: ReportTopCount) -> Self {
        let coverage = coverage(samples, monitor.plan.schedule.interval());
        let multiplexer_server = multiplexer_server_summary(samples);
        let sessions = session_summaries(samples);
        let mimux_server = group_summary(samples.iter().map(|sample| sample.mimux_server.as_ref()));
        let mimux_gui = group_summary(samples.iter().map(|sample| sample.mimux_gui.as_ref()));
        let system = system_summary(samples);
        let observations = observe(&Observed {
            coverage,
            multiplexer_server: multiplexer_server.as_ref(),
            sessions: &sessions,
            mimux_server: mimux_server.as_ref(),
            mimux_gui: mimux_gui.as_ref(),
            system: system.as_ref(),
            sessions_omitted: count(
                samples
                    .iter()
                    .filter(|sample| sample.sessions_omitted > 0)
                    .count(),
            ),
            multiplexer_unread: multiplexer_unread(samples),
        });
        Self {
            monitor,
            coverage,
            multiplexer_server,
            session_count: count(sessions.len()),
            sessions: shown_sessions(sessions, top),
            mimux_server,
            mimux_gui,
            system,
            traffic: TrafficSummary::new(
                samples.iter().filter_map(|sample| sample.traffic.as_ref()),
            ),
            observations,
        }
    }
}

/// The last multiplexer that did not answer, and how many samples one did not.
fn multiplexer_unread(samples: &[ResourceSample]) -> Option<(TerminalMultiplexer, u32)> {
    let mut unread = samples
        .iter()
        .filter_map(|sample| sample.multiplexer_unread);
    let last = unread.next_back()?;
    Some((last, count(unread.count()).saturating_add(1)))
}

fn coverage(samples: &[ResourceSample], interval: Duration) -> ReportCoverage {
    let mut coverage = ReportCoverage {
        first_sample_at: samples.first().map(|sample| sample.sampled_at),
        last_sample_at: samples.last().map(|sample| sample.sampled_at),
        sample_count: count(samples.len()),
        ..ReportCoverage::default()
    };
    for pair in samples.windows(2) {
        let pause = pair[1]
            .sampled_at
            .saturating_duration_since(pair[0].sampled_at);
        if pause > interval.saturating_mul(2) {
            coverage.gap_count += 1;
            coverage.gap_total += pause.saturating_sub(interval);
        }
    }
    coverage
}

#[derive(Default)]
struct CpuTally(Vec<f32>);

impl CpuTally {
    fn push(&mut self, share: Option<CpuPercent>) {
        if let Some(share) = share {
            self.0.push(share.get());
        }
    }

    #[expect(
        clippy::cast_precision_loss,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "shares and their ranks are small"
    )]
    fn summary(mut self) -> Option<CpuSummary> {
        if self.0.is_empty() {
            return None;
        }
        self.0.sort_by(f32::total_cmp);
        let rank = |fraction: f64| {
            let index = (fraction * self.0.len() as f64).ceil() as usize;
            CpuPercent(self.0[index.saturating_sub(1).min(self.0.len() - 1)])
        };
        let total = self.0.iter().map(|share| f64::from(*share)).sum::<f64>();
        Some(CpuSummary {
            average: CpuPercent((total / self.0.len() as f64) as f32),
            median: rank(0.5),
            p95: rank(0.95),
            max: CpuPercent(self.0[self.0.len() - 1]),
            samples: count(self.0.len()),
        })
    }
}

#[derive(Default)]
struct MemoryTally(Option<MemorySummary>);

impl MemoryTally {
    fn push(&mut self, rss: MemoryBytes) {
        match &mut self.0 {
            Some(summary) => {
                summary.last = rss;
                summary.max = summary.max.max(rss);
            }
            None => {
                self.0 = Some(MemorySummary {
                    first: rss,
                    last: rss,
                    max: rss,
                });
            }
        }
    }
}

fn multiplexer_server_summary(samples: &[ResourceSample]) -> Option<MultiplexerServerSummary> {
    let mut cpu = CpuTally::default();
    let mut rss = MemoryTally::default();
    let mut holders = Vec::new();
    let mut summary: Option<MultiplexerServerSummary> = None;
    for sample in samples {
        let Some(server) = &sample.multiplexer_server else {
            continue;
        };
        cpu.push(server.cpu);
        rss.push(server.rss);
        let sessions = count(sample.sessions.len()).saturating_add(sample.sessions_omitted);
        let summary = summary.get_or_insert(MultiplexerServerSummary {
            multiplexer: server.multiplexer(),
            pid: server.pid,
            restarts: 0,
            cpu: None,
            rss: MemorySummary {
                first: server.rss,
                last: server.rss,
                max: server.rss,
            },
            threads_max: 0,
            clients: None,
            sessions_last: 0,
            sessions_max: 0,
            holders: None,
        });
        if summary.pid != server.pid {
            summary.restarts += 1;
            summary.pid = server.pid;
        }
        summary.multiplexer = server.multiplexer();
        summary.threads_max = summary.threads_max.max(server.threads);
        match &server.companions {
            MultiplexerCompanions::Tmux { clients, .. } => {
                CountSummary::push(&mut summary.clients, *clients);
            }
            MultiplexerCompanions::HerdrCore {
                holders: sample_holders,
            } => holders.push(sample_holders.as_ref()),
        }
        summary.sessions_last = sessions;
        summary.sessions_max = summary.sessions_max.max(sessions);
    }
    let mut summary = summary?;
    summary.cpu = cpu.summary();
    summary.rss = rss.0?;
    summary.holders = group_summary(holders.into_iter());
    Some(summary)
}

#[derive(Default)]
struct SessionTally {
    samples: u32,
    cpu: CpuTally,
    rss: MemoryTally,
    processes_last: u32,
    processes_max: u32,
    clients: Option<CountSummary>,
    processes: HashMap<(ProcessId, ProcessCommand), ProcessTally>,
}

#[derive(Default)]
struct ProcessTally {
    samples: u32,
    cpu: CpuTally,
    rss_last: MemoryBytes,
    rss_max: MemoryBytes,
}

fn session_summaries(samples: &[ResourceSample]) -> Vec<SessionSummary> {
    let mut tallies = HashMap::<SessionName, SessionTally>::new();
    for session in samples.iter().flat_map(|sample| &sample.sessions) {
        let tally = tallies.entry(session.name.clone()).or_default();
        tally.samples += 1;
        tally.cpu.push(session.cpu);
        tally.rss.push(session.rss);
        tally.processes_last = session.processes;
        tally.processes_max = tally.processes_max.max(session.processes);
        if let Some(clients) = session.clients {
            CountSummary::push(&mut tally.clients, clients);
        }
        for process in &session.top_processes {
            let process_tally = tally
                .processes
                .entry((process.pid, process.command.clone()))
                .or_default();
            process_tally.samples += 1;
            process_tally.cpu.push(process.cpu);
            process_tally.rss_last = process.rss;
            process_tally.rss_max = process_tally.rss_max.max(process.rss);
        }
    }
    let mut sessions = tallies
        .into_iter()
        .filter_map(|(name, tally)| {
            Some(SessionSummary {
                name,
                samples: tally.samples,
                cpu: tally.cpu.summary(),
                rss: tally.rss.0?,
                processes_last: tally.processes_last,
                processes_max: tally.processes_max,
                clients: tally.clients,
                top_processes: top_process_summaries(tally.processes),
            })
        })
        .collect::<Vec<_>>();
    sessions.sort_by(busier_session);
    sessions
}

fn top_process_summaries(
    tallies: HashMap<(ProcessId, ProcessCommand), ProcessTally>,
) -> Vec<ProcessSummary> {
    let mut processes = tallies
        .into_iter()
        .map(|((pid, command), tally)| {
            let cpu = tally.cpu.summary();
            ProcessSummary {
                pid,
                command,
                samples: tally.samples,
                cpu_average: cpu.map(|cpu| cpu.average),
                cpu_max: cpu.map(|cpu| cpu.max),
                rss_last: tally.rss_last,
                rss_max: tally.rss_max,
            }
        })
        .collect::<Vec<_>>();
    let share = |process: &ProcessSummary| process.cpu_max.map_or(0.0, CpuPercent::get);
    processes.sort_by(|left, right| {
        share(right)
            .total_cmp(&share(left))
            .then(right.rss_max.cmp(&left.rss_max))
            .then(left.pid.cmp(&right.pid))
    });
    let busy = processes
        .iter()
        .take(REPORT_PROCESSES_BY_CPU_MAX)
        .take_while(|process| share(process) > 0.0)
        .count();
    let mut rest = processes.split_off(busy);
    rest.sort_by(|left, right| {
        right
            .rss_max
            .cmp(&left.rss_max)
            .then(left.pid.cmp(&right.pid))
    });
    processes.extend(
        rest.into_iter()
            .take(REPORT_PROCESSES_PER_SESSION_MAX - busy),
    );
    processes
}

fn session_cpu_average(session: &SessionSummary) -> f32 {
    session.cpu.map_or(0.0, |cpu| cpu.average.get())
}

fn busier_session(left: &SessionSummary, right: &SessionSummary) -> std::cmp::Ordering {
    session_cpu_average(right)
        .total_cmp(&session_cpu_average(left))
        .then(right.rss.max.cmp(&left.rss.max))
        .then(left.name.as_ref().cmp(right.name.as_ref()))
}

/// The `top` busiest sessions and the `top` largest, busiest first; `sessions` come busiest
/// first.
fn shown_sessions(sessions: Vec<SessionSummary>, top: ReportTopCount) -> Vec<SessionSummary> {
    let mut by_memory = (0..sessions.len()).collect::<Vec<_>>();
    by_memory.sort_by(|left, right| sessions[*right].rss.max.cmp(&sessions[*left].rss.max));
    let mut shown = vec![false; sessions.len()];
    for index in (0..sessions.len())
        .take(top.get())
        .chain(by_memory.into_iter().take(top.get()))
    {
        shown[index] = true;
    }
    sessions
        .into_iter()
        .zip(shown)
        .filter_map(|(session, shown)| shown.then_some(session))
        .collect()
}

fn group_summary<'sample>(
    usages: impl Iterator<Item = Option<&'sample ProcessGroupUsage>>,
) -> Option<ProcessGroupSummary> {
    let mut cpu = CpuTally::default();
    let mut rss = MemoryTally::default();
    let (mut samples, mut processes_last, mut processes_max) = (0, 0, 0);
    for usage in usages.flatten() {
        samples += 1;
        cpu.push(usage.cpu);
        rss.push(usage.rss);
        processes_last = usage.processes;
        processes_max = processes_max.max(usage.processes);
    }
    Some(ProcessGroupSummary {
        samples,
        cpu: cpu.summary(),
        rss: rss.0?,
        processes_last,
        processes_max,
    })
}

#[expect(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    reason = "load averages need only a few significant digits"
)]
fn system_summary(samples: &[ResourceSample]) -> Option<SystemSummary> {
    let last = samples.last()?.system;
    let loads = samples
        .iter()
        .map(|sample| f64::from(sample.system.load_average.one_minute));
    Some(SystemSummary {
        cpu_count: last.cpu_count,
        load_average_mean: (loads.clone().sum::<f64>() / samples.len() as f64) as f32,
        load_average_max: loads.fold(0.0, f64::max) as f32,
        memory_total: last.memory_total,
        memory_available_min: samples
            .iter()
            .map(|sample| sample.system.memory_available)
            .min()
            .unwrap_or_default(),
        memory_available_last: last.memory_available,
    })
}

struct Observed<'report> {
    coverage: ReportCoverage,
    multiplexer_server: Option<&'report MultiplexerServerSummary>,
    sessions: &'report [SessionSummary],
    mimux_server: Option<&'report ProcessGroupSummary>,
    mimux_gui: Option<&'report ProcessGroupSummary>,
    system: Option<&'report SystemSummary>,
    sessions_omitted: u32,
    /// The last multiplexer that did not answer, and how many samples one did not.
    multiplexer_unread: Option<(TerminalMultiplexer, u32)>,
}

/// Findings from the thresholds, as many as fit beside the caveats, then every caveat, which
/// qualifies the figures the findings come from.
fn observe(observed: &Observed<'_>) -> Vec<ResourceObservation> {
    let caveats = caveats(observed);
    let mut observations = findings(observed);
    observations.truncate(OBSERVATIONS_MAX - caveats.len());
    observations.extend(caveats);
    observations
}

fn findings(observed: &Observed<'_>) -> Vec<ResourceObservation> {
    let mut observations = Vec::new();
    if let Some(system) = observed.system {
        if percent_of(system.memory_available_min, system.memory_total)
            < MEMORY_AVAILABLE_PERCENT_MIN
        {
            observations.push(ResourceObservation::LowMemoryAvailable {
                min: system.memory_available_min,
                total: system.memory_total,
            });
        }
        if system.cpu_count > 0
            && f64::from(system.load_average_mean) >= f64::from(system.cpu_count)
        {
            observations.push(ResourceObservation::HighLoad {
                mean: system.load_average_mean,
                cpu_count: system.cpu_count,
            });
        }
    }
    let long_enough = observed.coverage.covered() >= OBSERVED_COVERAGE_MIN;
    let subjects = observed_subjects(observed);
    if long_enough {
        for (subject, cpu, _, steady_min, _) in &subjects {
            if let Some(median) = steady_median(*cpu, *steady_min) {
                observations.push(ResourceObservation::SteadyCpu {
                    subject: subject.clone(),
                    median,
                });
            }
        }
        observations.extend(busy_processes(observed));
        for (subject, _, rss, _, growth_min) in &subjects {
            if let Some((growth, percent)) = memory_growth(*rss, *growth_min) {
                observations.push(ResourceObservation::MemoryGrew {
                    subject: subject.clone(),
                    growth,
                    percent,
                });
            }
        }
        observations.extend(idle_sessions(observed.sessions));
    }
    let detached = observed
        .sessions
        .iter()
        .filter(|session| session.clients.is_some_and(|clients| clients.max == 0))
        .collect::<Vec<_>>();
    if count(detached.len()) >= DETACHED_SESSIONS_MIN {
        observations.push(ResourceObservation::DetachedSessions {
            count: count(detached.len()),
            rss: detached
                .iter()
                .fold(MemoryBytes::default(), |total, session| {
                    total.saturating_add(session.rss.last)
                }),
        });
    }
    observations
}

/// What makes the figures less complete or comparable than they look; at most one of each kind.
fn caveats(observed: &Observed<'_>) -> Vec<ResourceObservation> {
    let mut observations = Vec::new();
    if let Some(server) = observed
        .multiplexer_server
        .filter(|server| server.restarts > 0)
    {
        observations.push(ResourceObservation::MultiplexerServerRestarted {
            multiplexer: server.multiplexer,
            restarts: server.restarts,
        });
    }
    if observed.coverage.gap_count > 0 {
        observations.push(ResourceObservation::SamplingGaps {
            count: observed.coverage.gap_count,
            total: observed.coverage.gap_total,
        });
    }
    if observed.sessions_omitted > 0 {
        observations.push(ResourceObservation::SessionsOmitted {
            samples: observed.sessions_omitted,
        });
    }
    if let Some((multiplexer, samples)) = observed.multiplexer_unread {
        observations.push(ResourceObservation::MultiplexerUnread {
            multiplexer,
            samples,
        });
    }
    observations
}

type ObservedSubject = (
    ObservationSubject,
    Option<CpuSummary>,
    MemorySummary,
    CpuPercent,
    MemoryBytes,
);

/// Each subject with its CPU and memory and the thresholds it is held to.
fn observed_subjects(observed: &Observed<'_>) -> Vec<ObservedSubject> {
    let mut subjects = Vec::new();
    if let Some(server) = observed.multiplexer_server {
        subjects.push((
            ObservationSubject::MultiplexerServer(server.multiplexer),
            server.cpu,
            server.rss,
            MULTIPLEXER_SERVER_STEADY_CPU_MIN,
            MULTIPLEXER_SERVER_MEMORY_GROWTH_MIN,
        ));
        if let Some(holders) = &server.holders {
            subjects.push((
                ObservationSubject::HerdrCoreHolders,
                holders.cpu,
                holders.rss,
                MULTIPLEXER_SERVER_STEADY_CPU_MIN,
                MULTIPLEXER_SERVER_MEMORY_GROWTH_MIN,
            ));
        }
    }
    if let Some(server) = observed.mimux_server {
        subjects.push((
            ObservationSubject::MimuxServer,
            server.cpu,
            server.rss,
            MIMUX_STEADY_CPU_MIN,
            MIMUX_MEMORY_GROWTH_MIN,
        ));
    }
    if let Some(gui) = observed.mimux_gui {
        subjects.push((
            ObservationSubject::MimuxGui,
            gui.cpu,
            gui.rss,
            MIMUX_STEADY_CPU_MIN,
            MIMUX_MEMORY_GROWTH_MIN,
        ));
    }
    subjects.extend(observed.sessions.iter().map(|session| {
        (
            ObservationSubject::Session(session.name.clone()),
            session.cpu,
            session.rss,
            SESSION_STEADY_CPU_MIN,
            SESSION_MEMORY_GROWTH_MIN,
        )
    }));
    subjects
}

fn steady_median(cpu: Option<CpuSummary>, steady_min: CpuPercent) -> Option<CpuPercent> {
    let cpu = cpu?;
    (count_usize(cpu.samples) >= OBSERVED_CPU_SHARES_MIN && cpu.median >= steady_min)
        .then_some(cpu.median)
}

fn memory_growth(rss: MemorySummary, growth_min: MemoryBytes) -> Option<(MemoryChange, u64)> {
    let growth = rss.growth();
    let grown = u64::try_from(growth.bytes()).ok()?;
    let percent = grown.saturating_mul(100).checked_div(rss.first.get())?;
    (grown >= growth_min.get() && percent >= MEMORY_GROWTH_PERCENT_MIN).then_some((growth, percent))
}

fn busy_processes(observed: &Observed<'_>) -> Vec<ResourceObservation> {
    let listed_min = (observed.coverage.sample_count / 2).max(3);
    let mut busy = observed
        .sessions
        .iter()
        .flat_map(|session| {
            session.top_processes.iter().filter_map(|process| {
                let average = process.cpu_average?;
                (process.samples >= listed_min && average >= BUSY_PROCESS_CPU_MIN).then(|| {
                    ResourceObservation::BusyProcess {
                        session: session.name.clone(),
                        command: process.command.clone(),
                        pid: process.pid,
                        average,
                        samples: process.samples,
                    }
                })
            })
        })
        .collect::<Vec<_>>();
    let average = |observation: &ResourceObservation| match observation {
        ResourceObservation::BusyProcess { average, .. } => average.get(),
        _ => 0.0,
    };
    busy.sort_by(|left, right| average(right).total_cmp(&average(left)));
    busy.truncate(BUSY_PROCESS_OBSERVATIONS_MAX);
    busy
}

fn idle_sessions(sessions: &[SessionSummary]) -> Vec<ResourceObservation> {
    let mut idle = sessions
        .iter()
        .filter(|session| {
            session.rss.last >= IDLE_SESSION_MEMORY_MIN
                && session.cpu.is_some_and(|cpu| {
                    count_usize(cpu.samples) >= OBSERVED_CPU_SHARES_MIN
                        && cpu.p95 < IDLE_SESSION_CPU_P95_MAX
                })
        })
        .collect::<Vec<_>>();
    idle.sort_by_key(|session| std::cmp::Reverse(session.rss.last));
    idle.into_iter()
        .map(|session| ResourceObservation::IdleSessionMemory {
            session: session.name.clone(),
            rss: session.rss.last,
            clients: session.clients.map(|clients| clients.last),
            largest: session
                .top_processes
                .iter()
                .max_by_key(|process| process.rss_last)
                .map(|process| (process.command.clone(), process.rss_last)),
        })
        .collect()
}

fn percent_of(part: MemoryBytes, whole: MemoryBytes) -> u64 {
    part.get()
        .saturating_mul(100)
        .checked_div(whole.get())
        .unwrap_or(100)
}

fn count(value: usize) -> u32 {
    u32::try_from(value).unwrap_or(u32::MAX)
}

fn count_usize(value: u32) -> usize {
    usize::try_from(value).unwrap_or(usize::MAX)
}

impl Display for CpuSummary {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "cpu avg {} p95 {} max {}",
            self.average, self.p95, self.max
        )
    }
}

impl Display for MemorySummary {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        if self.first == self.last && self.last == self.max {
            return write!(formatter, "rss {}", self.last);
        }
        write!(
            formatter,
            "rss {} -> {} (max {}, {})",
            self.first,
            self.last,
            self.max,
            self.growth()
        )
    }
}

fn write_cpu(formatter: &mut Formatter<'_>, cpu: Option<CpuSummary>) -> fmt::Result {
    match cpu {
        Some(cpu) => write!(formatter, "{cpu}, "),
        None => Ok(()),
    }
}

impl Display for ProcessGroupSummary {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        write_cpu(formatter, self.cpu)?;
        write!(
            formatter,
            "{}, {} {}",
            self.rss,
            self.processes_last,
            plural(self.processes_last, "process", "processes")
        )?;
        if self.processes_max > self.processes_last {
            write!(formatter, " (max {})", self.processes_max)?;
        }
        Ok(())
    }
}

/// Its line, and its holders' line under herdr-core.
impl Display for MultiplexerServerSummary {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "{}: pid {}, ",
            multiplexer_server_name(self.multiplexer),
            self.pid
        )?;
        write_cpu(formatter, self.cpu)?;
        write!(
            formatter,
            "{}, {} {}, ",
            self.rss,
            self.threads_max,
            plural(self.threads_max, "thread", "threads"),
        )?;
        if let Some(clients) = self.clients {
            write!(
                formatter,
                "clients {} (max {}), ",
                clients.last, clients.max
            )?;
        }
        writeln!(
            formatter,
            "sessions {} (max {})",
            self.sessions_last, self.sessions_max
        )?;
        if let Some(holders) = &self.holders {
            writeln!(formatter, "{HERDR_CORE_HOLDERS_NAME}: {holders}")?;
        }
        Ok(())
    }
}

impl Display for ProcessSummary {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        write!(formatter, "{} pid {}: ", self.command, self.pid)?;
        if let (Some(max), Some(average)) = (self.cpu_max, self.cpu_average) {
            write!(formatter, "cpu max {max} avg {average}, ")?;
        }
        write!(
            formatter,
            "rss max {}, listed in {} {}",
            self.rss_max,
            self.samples,
            plural(self.samples, "sample", "samples")
        )
    }
}

impl Display for ResourceReport {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        writeln!(formatter, "monitor: {}", self.monitor)?;
        let coverage = self.coverage;
        let (Some(first), Some(last)) = (coverage.first_sample_at, coverage.last_sample_at) else {
            return writeln!(formatter, "samples: none yet");
        };
        write!(
            formatter,
            "samples: {} over {} from {first} to {last}",
            coverage.sample_count,
            CompactDuration(coverage.covered())
        )?;
        if coverage.gap_count > 0 {
            write!(
                formatter,
                ", {} {} totaling {}",
                coverage.gap_count,
                plural(coverage.gap_count, "gap", "gaps"),
                CompactDuration(coverage.gap_total)
            )?;
        }
        writeln!(formatter)?;
        if let Some(server) = &self.multiplexer_server {
            write!(formatter, "{server}")?;
        }
        if let Some(server) = &self.mimux_server {
            writeln!(formatter, "mimux-server: {server}")?;
        }
        if let Some(gui) = &self.mimux_gui {
            writeln!(formatter, "mimux-gui: {gui}")?;
        }
        if let Some(system) = &self.system {
            writeln!(
                formatter,
                "system: {} CPUs, load avg {:.1} max {:.1}, memory available min {} (last {}) of {}",
                system.cpu_count,
                system.load_average_mean,
                system.load_average_max,
                system.memory_available_min,
                system.memory_available_last,
                system.memory_total
            )?;
        }
        if self.session_count > 0 {
            writeln!(
                formatter,
                "sessions: {}, showing {} by CPU and memory",
                self.session_count,
                self.sessions.len()
            )?;
        }
        for session in &self.sessions {
            write!(formatter, "- {}: ", session.name)?;
            write_cpu(formatter, session.cpu)?;
            write!(
                formatter,
                "{}, {} {}",
                session.rss,
                session.processes_last,
                plural(session.processes_last, "process", "processes"),
            )?;
            if let Some(clients) = session.clients {
                write!(
                    formatter,
                    ", {} {}",
                    clients.last,
                    plural(clients.last, "client", "clients")
                )?;
            }
            writeln!(formatter)?;
            for process in &session.top_processes {
                writeln!(formatter, "  - {process}")?;
            }
        }
        if let Some(traffic) = self
            .traffic
            .as_ref()
            .filter(|traffic| !traffic.usage.is_empty())
        {
            writeln!(
                formatter,
                "traffic over {} {}, sent to each client and received from it:",
                traffic.intervals,
                plural(traffic.intervals, "interval", "intervals")
            )?;
            write_clients(formatter, &traffic.usage, |client| traffic.peak(client))?;
        }
        if !self.observations.is_empty() {
            writeln!(formatter, "observations:")?;
            for observation in &self.observations {
                writeln!(formatter, "- {observation}")?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::resource_monitors::{
        ResourceMonitorId, ResourceMonitorPlan, ResourceMonitorSchedule,
        reading::{LoadAverage, SystemUsage},
        sample::{MultiplexerServerUsage, ProcessUsage, SessionUsage},
    };

    const MINUTE_MICROS: i64 = 60_000_000;

    fn monitor(sample_count: u32) -> ResourceMonitor {
        ResourceMonitor {
            plan: ResourceMonitorPlan {
                id: ResourceMonitorId::from_bits(0xa1b2_c3d4),
                label: None,
                started_at: MonitorTime::from_unix_micros(0),
                schedule: ResourceMonitorSchedule::try_new(
                    Duration::from_hours(1),
                    Some(Duration::from_mins(1)),
                )
                .unwrap(),
            },
            ending: None,
            sample_count,
            last_sample_at: None,
        }
    }

    fn mib(value: u64) -> MemoryBytes {
        MemoryBytes::MIB.saturating_mul(value)
    }

    fn name(value: &str) -> SessionName {
        SessionName::try_new(value.to_owned()).unwrap()
    }

    fn session(
        value: &str,
        share: Option<CpuPercent>,
        rss: MemoryBytes,
        clients: Option<u32>,
    ) -> SessionUsage {
        SessionUsage {
            name: name(value),
            cpu: share,
            rss,
            processes: 3,
            panes: 1,
            clients,
            top_processes: Vec::new(),
        }
    }

    fn sample(minute: i64, sessions: Vec<SessionUsage>) -> ResourceSample {
        ResourceSample {
            sampled_at: MonitorTime::from_unix_micros(minute * MINUTE_MICROS),
            multiplexer_unread: None,
            multiplexer_server: Some(MultiplexerServerUsage {
                pid: ProcessId::new(10),
                cpu: (minute > 0).then_some(CpuPercent(1.0)),
                rss: mib(12),
                threads: 1,
                companions: MultiplexerCompanions::Tmux {
                    clients: 2,
                    control_clients: 1,
                },
            }),
            sessions,
            sessions_omitted: 0,
            mimux_server: Some(ProcessGroupUsage {
                cpu: (minute > 0).then_some(CpuPercent(2.0)),
                rss: mib(40),
                processes: 5,
            }),
            mimux_gui: None,
            system: SystemUsage {
                cpu_count: 8,
                load_average: LoadAverage {
                    one_minute: 2.0,
                    five_minutes: 2.0,
                    fifteen_minutes: 2.0,
                },
                memory_total: MemoryBytes::GIB.saturating_mul(16),
                memory_available: MemoryBytes::GIB.saturating_mul(8),
            },
            traffic: None,
        }
    }

    /// Ten minutes of a busy, growing session; an idle one holding memory; and a pause from
    /// minute 4 to minute 8.
    fn recording() -> Vec<ResourceSample> {
        [0, 1, 2, 3, 8, 9, 10]
            .into_iter()
            .map(|minute: i64| {
                let growth = u64::try_from(minute).unwrap() * 100;
                let mut build = session(
                    "build",
                    (minute > 0).then_some(CpuPercent(if minute == 9 { 400.0 } else { 120.0 })),
                    mib(500 + growth),
                    Some(1),
                );
                build.top_processes = vec![ProcessUsage {
                    pid: ProcessId::new(22),
                    command: ProcessCommand::new("cargo".to_owned()),
                    cpu: (minute > 0).then_some(CpuPercent(110.0)),
                    rss: mib(300 + growth),
                }];
                let mut notes = session(
                    "notes",
                    (minute > 0).then_some(CpuPercent(0.0)),
                    mib(1500),
                    Some(0),
                );
                notes.top_processes = vec![ProcessUsage {
                    pid: ProcessId::new(31),
                    command: ProcessCommand::new("node".to_owned()),
                    cpu: None,
                    rss: mib(1400),
                }];
                sample(minute, vec![build, notes])
            })
            .collect()
    }

    #[test]
    fn summaries_cover_the_recording_and_note_its_gaps() {
        let report = ResourceReport::new(monitor(7), &recording(), ReportTopCount::DEFAULT);
        assert_eq!(report.coverage.sample_count, 7);
        assert_eq!(report.coverage.gap_count, 1);
        assert_eq!(report.coverage.gap_total, Duration::from_mins(4));
        assert_eq!(report.coverage.covered(), Duration::from_mins(10));
        let names = report
            .sessions
            .iter()
            .map(|session| session.name.as_ref())
            .collect::<Vec<_>>();
        assert_eq!(names, ["build", "notes"]);
        let build = &report.sessions[0];
        let build_cpu = build.cpu.unwrap();
        assert_eq!(build_cpu.samples, 6);
        assert_eq!(build_cpu.median, CpuPercent(120.0));
        assert_eq!(build_cpu.max, CpuPercent(400.0));
        assert!((build_cpu.average.get() - 166.67).abs() < 0.01);
        assert_eq!(build.rss.first, mib(500));
        assert_eq!(build.rss.growth(), mib(1500).change_since(mib(500)));
        assert_eq!(build.top_processes[0].command.as_ref(), "cargo");
        assert_eq!(build.top_processes[0].samples, 7);
        let server = report.multiplexer_server.unwrap();
        assert_eq!(
            (server.clients, server.sessions_max, server.holders),
            (Some(CountSummary { last: 2, max: 2 }), 2, None)
        );
        assert_eq!(server.cpu.unwrap().average, CpuPercent(1.0));
        assert!(report.mimux_gui.is_none());
    }

    #[test]
    fn observations_follow_their_thresholds() {
        let report = ResourceReport::new(monitor(7), &recording(), ReportTopCount::DEFAULT);
        let lines = report
            .observations
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>();
        assert_eq!(
            lines,
            [
                "session build kept CPUs busy: median 120.0%",
                "cargo (pid 22) in session build averaged 110.0% CPU over 7 samples",
                "session build's memory grew +1000.0 MiB (+200%)",
                "idle session notes holds 1.46 GiB with 0 clients; largest node 1.37 GiB",
                "sampling paused 1 time for 4m in total, as while the server was down; CPU shares resume one sample later",
            ]
        );
    }

    #[test]
    fn caveats_survive_a_crowd_of_findings() {
        let mut samples = [0, 1, 2, 3, 8, 9, 10]
            .into_iter()
            .map(|minute| {
                let sessions = (0..20)
                    .map(|index| {
                        session(
                            &format!("busy{index:02}"),
                            (minute > 0).then_some(CpuPercent(100.0)),
                            mib(100),
                            Some(1),
                        )
                    })
                    .collect();
                sample(minute, sessions)
            })
            .collect::<Vec<_>>();
        for sample in &mut samples[5..] {
            sample.multiplexer_server.as_mut().unwrap().pid = ProcessId::new(11);
            sample.sessions_omitted = 3;
        }
        let mut unread = sample(11, Vec::new());
        unread.multiplexer_unread = Some(TerminalMultiplexer::Tmux);
        unread.multiplexer_server = None;
        samples.push(unread);
        let report = ResourceReport::new(monitor(7), &samples, ReportTopCount::DEFAULT);
        let lines = report
            .observations
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>();
        assert_eq!(lines.len(), OBSERVATIONS_MAX);
        assert_eq!(
            lines[OBSERVATIONS_MAX - 4..],
            [
                "the tmux server restarted 1 time; its memory figures span servers",
                "sampling paused 1 time for 4m in total, as while the server was down; CPU shares resume one sample later",
                "2 samples kept only the 64 busiest and largest sessions",
                "tmux server and session figures are missing from 1 sample, as tmux did not answer",
            ]
        );
    }

    #[test]
    fn observations_agree_in_number_with_their_sample_counts() {
        let busy = |samples| ResourceObservation::BusyProcess {
            session: SessionName::try_new("build".to_owned()).unwrap(),
            command: ProcessCommand::new("cargo".to_owned()),
            pid: ProcessId::new(22),
            average: CpuPercent(80.0),
            samples,
        };
        assert_eq!(
            busy(1).to_string(),
            "cargo (pid 22) in session build averaged 80.0% CPU over 1 sample"
        );
        assert!(busy(2).to_string().ends_with("over 2 samples"));
        assert_eq!(
            ResourceObservation::SessionsOmitted { samples: 1 }.to_string(),
            "1 sample kept only the 64 busiest and largest sessions"
        );
    }

    #[test]
    fn short_recordings_observe_only_what_needs_no_trend() {
        let samples = recording().into_iter().take(3).collect::<Vec<_>>();
        let report = ResourceReport::new(monitor(3), &samples, ReportTopCount::DEFAULT);
        assert!(report.observations.is_empty(), "{:?}", report.observations);
    }

    #[test]
    fn many_detached_sessions_and_scarce_memory_are_noted() {
        let mut samples = vec![sample(
            0,
            (0..6)
                .map(|index| session(&format!("old{index}"), None, mib(100), Some(0)))
                .collect(),
        )];
        samples[0].system.memory_available = MemoryBytes::GIB;
        samples[0].system.load_average.one_minute = 9.0;
        let report = ResourceReport::new(monitor(1), &samples, ReportTopCount::try_new(2).unwrap());
        assert_eq!(report.session_count, 6);
        assert_eq!(report.sessions.len(), 2);
        let lines = report
            .observations
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>();
        assert_eq!(
            lines,
            [
                "available memory fell to 1.00 GiB of 16.00 GiB (6%)",
                "the 1-minute load averaged 9.0 on 8 CPUs",
                "6 sessions had no client throughout, holding 600.0 MiB",
            ]
        );
    }

    #[test]
    fn the_text_reads_as_one_line_per_subject() {
        let samples = recording();
        let report = ResourceReport::new(monitor(7), &samples, ReportTopCount::try_new(1).unwrap());
        let text = report.to_string();
        let lines = text.lines().collect::<Vec<_>>();
        assert_eq!(
            lines[..4],
            [
                "monitor: a1b2c3d4 running started 1970-01-01T00:00:00Z deadline 1970-01-01T01:00:00Z every 1m, 7 samples",
                "samples: 7 over 10m from 1970-01-01T00:00:00Z to 1970-01-01T00:10:00Z, 1 gap totaling 4m",
                "tmux server: pid 10, cpu avg 1.0% p95 1.0% max 1.0%, rss 12.0 MiB, 1 thread, clients 2 (max 2), sessions 2 (max 2)",
                "mimux-server: cpu avg 2.0% p95 2.0% max 2.0%, rss 40.0 MiB, 5 processes",
            ]
        );
        assert!(
            text.contains("sessions: 2, showing 1 by CPU and memory\n"),
            "{text}"
        );
        assert!(
            text.contains("  - cargo pid 22: cpu max 110.0% avg 110.0%, rss max 1.27 GiB, listed in 7 samples\n"),
            "{text}"
        );
        assert!(report.to_string().len() < 2048);
    }

    #[test]
    fn herdr_core_reports_its_server_and_holders_without_client_counts() {
        let samples = recording()
            .into_iter()
            .enumerate()
            .map(|(index, mut sample)| {
                let growth = u64::try_from(index).unwrap() * 16;
                sample.multiplexer_server = Some(MultiplexerServerUsage {
                    pid: ProcessId::new(10),
                    cpu: sample.multiplexer_server.unwrap().cpu,
                    rss: mib(40),
                    threads: 6,
                    companions: MultiplexerCompanions::HerdrCore {
                        holders: Some(ProcessGroupUsage {
                            cpu: (index > 0).then_some(CpuPercent(0.5)),
                            rss: mib(8 + growth),
                            processes: 1,
                        }),
                    },
                });
                for session in &mut sample.sessions {
                    session.clients = None;
                }
                sample.sessions.extend(
                    (0..5).map(|other| session(&format!("quiet{other}"), None, mib(10), None)),
                );
                sample
            })
            .collect::<Vec<_>>();
        let report = ResourceReport::new(monitor(7), &samples, ReportTopCount::try_new(1).unwrap());
        let server = report.multiplexer_server.as_ref().unwrap();
        assert_eq!(
            (server.multiplexer, server.clients),
            (TerminalMultiplexer::HerdrCore, None)
        );
        assert_eq!(server.holders.unwrap().rss.last, mib(104));
        let text = report.to_string();
        let lines = text.lines().collect::<Vec<_>>();
        assert_eq!(
            lines[2..4],
            [
                "herdr-core server: pid 10, cpu avg 1.0% p95 1.0% max 1.0%, rss 40.0 MiB, 6 threads, sessions 7 (max 7)",
                "herdr-core holders: cpu avg 0.5% p95 0.5% max 0.5%, rss 8.0 MiB -> 104.0 MiB (max 104.0 MiB, +96.0 MiB), 1 process",
            ]
        );
        assert!(
            text.contains("\n- build: cpu avg 166.7% p95 400.0% max 400.0%, rss 500.0 MiB -> 1.46 GiB (max 1.46 GiB, +1000.0 MiB), 3 processes\n"),
            "{text}"
        );
        let observations = report
            .observations
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>();
        assert!(
            observations
                .contains(&"the herdr-core holders' memory grew +96.0 MiB (+1200%)".to_owned()),
            "{observations:?}"
        );
        assert!(
            observations
                .contains(&"idle session notes holds 1.46 GiB; largest node 1.37 GiB".to_owned()),
            "{observations:?}"
        );
        assert!(
            !observations
                .iter()
                .any(|observation| observation.contains("no client")),
            "{observations:?}"
        );

        let mut unread = samples;
        unread[6].multiplexer_server = None;
        unread[6].sessions.clear();
        unread[6].multiplexer_unread = Some(TerminalMultiplexer::HerdrCore);
        let report = ResourceReport::new(monitor(7), &unread, ReportTopCount::DEFAULT);
        assert_eq!(
            report.observations.last().unwrap().to_string(),
            "herdr-core server and session figures are missing from 1 sample, as herdr-core did not answer"
        );
    }

    #[test]
    fn a_recording_without_samples_says_so() {
        let report = ResourceReport::new(monitor(0), &[], ReportTopCount::DEFAULT);
        assert!(report.to_string().ends_with("samples: none yet\n"));
        assert_eq!(report.observations, []);
    }
}
