//! One sample of usage, computed from a reading and the baseline the previous reading left.
//!
//! A session owns every process descending from one of its panes' processes; mimux-server and
//! mimux-gui own theirs, and the nearest owning ancestor wins. A group's CPU share sums what each
//! process it holds now used since the baseline: its own time and that of the children it reaped
//! since, less what those children had used by the baseline, which counted then. Processes that
//! started and ended between samples still count, and a process that moves to another group, as
//! when its pane moves to another session, brings only its time since the baseline. A process's
//! own share counts its own time.

use std::{
    collections::{HashMap, HashSet},
    time::Duration,
};

use super::{
    CpuPercent, MemoryBytes, MonitorTime, ProcessCommand, ProcessId,
    reading::{ProcessReading, ResourceReading, SystemUsage, TmuxLayout},
};
use crate::SessionName;

pub const SESSIONS_PER_SAMPLE_MAX: usize = 64;
pub const TOP_PROCESSES_PER_SESSION_MAX: usize = 4;
/// How many of a session's top processes are its busiest; the rest are its largest.
const TOP_PROCESSES_BY_CPU_MAX: usize = 2;
const TOP_PROCESS_CPU_MIN: CpuPercent = CpuPercent(1.0);
const TOP_PROCESS_RSS_MIN: MemoryBytes = MemoryBytes::new(16 * 1024 * 1024);
/// Bounds the walk from a process to the group owning it.
const ANCESTRY_DEPTH_MAX: usize = 64;
/// The command name of the native client's processes.
pub const MIMUX_GUI_COMMAND: &str = "mimux-gui";

#[derive(Clone, Debug, PartialEq)]
pub struct ResourceSample {
    pub sampled_at: MonitorTime,
    /// Set when tmux did not answer, which leaves the sample without a tmux server or sessions.
    pub tmux_unread: bool,
    /// Absent without a tmux server.
    pub tmux_server: Option<TmuxServerUsage>,
    /// At most [`SESSIONS_PER_SAMPLE_MAX`], by name; the busiest and largest are kept.
    pub sessions: Vec<SessionUsage>,
    pub sessions_omitted: u32,
    pub mimux_server: Option<ProcessGroupUsage>,
    /// Absent while no mimux-gui runs.
    pub mimux_gui: Option<ProcessGroupUsage>,
    pub system: SystemUsage,
}

/// Each CPU share is absent in the first sample after a start or resume, which has no baseline.
#[derive(Clone, Debug, PartialEq)]
pub struct TmuxServerUsage {
    pub pid: ProcessId,
    pub cpu: Option<CpuPercent>,
    pub rss: MemoryBytes,
    pub threads: u32,
    /// Clients that draw a session, such as terminals and mimux's attachments.
    pub clients: u32,
    pub control_clients: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SessionUsage {
    pub name: SessionName,
    pub cpu: Option<CpuPercent>,
    /// The sum of its processes' resident memory, which counts shared pages once per process.
    pub rss: MemoryBytes,
    pub processes: u32,
    pub panes: u32,
    /// Clients drawing it, apart from control-mode ones.
    pub clients: u32,
    /// At most [`TOP_PROCESSES_PER_SESSION_MAX`]: its busiest, then its largest, leaving out
    /// small idle ones.
    pub top_processes: Vec<ProcessUsage>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ProcessUsage {
    pub pid: ProcessId,
    pub command: ProcessCommand,
    pub cpu: Option<CpuPercent>,
    pub rss: MemoryBytes,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ProcessGroupUsage {
    pub cpu: Option<CpuPercent>,
    pub rss: MemoryBytes,
    pub processes: u32,
}

/// The CPU times one reading found, which the next sample's shares are measured from.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SampleBaseline {
    uptime: Duration,
    processes: HashMap<ProcessId, BaselineProcess>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct BaselineProcess {
    started_after_boot_ticks: u64,
    parent_pid: ProcessId,
    cpu_ticks: u64,
    reaped_children_cpu_ticks: u64,
}

impl BaselineProcess {
    const fn new(process: &ProcessReading) -> Self {
        Self {
            started_after_boot_ticks: process.started_after_boot_ticks,
            parent_pid: process.parent_pid,
            cpu_ticks: process.cpu_ticks,
            reaped_children_cpu_ticks: process.reaped_children_cpu_ticks,
        }
    }

    const fn total_ticks(self) -> u64 {
        self.cpu_ticks
            .saturating_add(self.reaped_children_cpu_ticks)
    }
}

/// What one process used since the baseline.
#[derive(Clone, Copy)]
struct ProcessTicks {
    own: u64,
    /// Its own time and that of the children it reaped since, less what they had used by the
    /// baseline.
    with_reaped: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SampledResources {
    pub sample: ResourceSample,
    pub baseline: SampleBaseline,
}

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
enum ProcessGroup {
    Session(SessionName),
    MimuxServer,
    MimuxGui,
}

#[derive(Default)]
struct GroupTally {
    processes: u32,
    rss: MemoryBytes,
    /// What its processes used since the baseline.
    ticks: u64,
    members: Vec<ProcessUsage>,
}

/// Samples `reading`, measuring CPU shares from `baseline`, and returns the baseline for the
/// next sample.
#[must_use]
pub fn sample_resources(
    reading: &ResourceReading,
    baseline: Option<&SampleBaseline>,
) -> SampledResources {
    let elapsed = baseline
        .map(|baseline| reading.uptime.saturating_sub(baseline.uptime))
        .filter(|elapsed| !elapsed.is_zero());
    let share =
        |ticks: Option<u64>| CpuPercent::from_ticks(ticks?, reading.ticks_per_second, elapsed?);
    let processes = reading
        .processes
        .iter()
        .map(|process| (process.pid, process))
        .collect::<HashMap<_, _>>();
    let roots = group_roots(reading);
    let reaped_before = baseline
        .map(|baseline| counted_before_reaping(baseline, &processes))
        .unwrap_or_default();
    let ticks_since = |process: &ProcessReading| {
        ticks_since_baseline(
            process,
            baseline?,
            reaped_before.get(&process.pid).copied().unwrap_or_default(),
            reading.ticks_per_second,
        )
    };
    let mut tallies = HashMap::<ProcessGroup, GroupTally>::new();
    for process in &reading.processes {
        let Some(group) = owning_group(process, &processes, &roots) else {
            continue;
        };
        let ticks = ticks_since(process);
        let tally = tallies.entry(group.clone()).or_default();
        tally.processes += 1;
        tally.rss = tally.rss.saturating_add(process.rss);
        tally.ticks = tally
            .ticks
            .saturating_add(ticks.map_or(0, |ticks| ticks.with_reaped));
        if matches!(group, ProcessGroup::Session(_)) {
            tally.members.push(ProcessUsage {
                pid: process.pid,
                command: process.command.clone(),
                cpu: share(ticks.map(|ticks| ticks.own)),
                rss: process.rss,
            });
        }
    }
    let group_share = |tally: &GroupTally| share(baseline.map(|_| tally.ticks));
    let group_usage = |group: &ProcessGroup| {
        tallies.get(group).map(|tally| ProcessGroupUsage {
            cpu: group_share(tally),
            rss: tally.rss,
            processes: tally.processes,
        })
    };
    let tmux_server = reading.tmux.reading().and_then(|tmux| {
        let server = processes.get(&tmux.server_pid)?;
        let control_clients = tmux.clients.iter().filter(|client| client.control).count();
        Some(TmuxServerUsage {
            pid: server.pid,
            cpu: share(ticks_since(server).map(|ticks| ticks.own)),
            rss: server.rss,
            threads: server.threads,
            clients: count(tmux.clients.len() - control_clients),
            control_clients: count(control_clients),
        })
    });
    let mimux_server = group_usage(&ProcessGroup::MimuxServer);
    let mimux_gui = group_usage(&ProcessGroup::MimuxGui);
    let mut sessions = session_usages(reading, &mut tallies, group_share);
    let sessions_omitted = sessions.len().saturating_sub(SESSIONS_PER_SAMPLE_MAX);
    if sessions_omitted > 0 {
        sessions.sort_by(|left, right| busiest_first(left.cpu, left.rss, right.cpu, right.rss));
        sessions.truncate(SESSIONS_PER_SAMPLE_MAX);
    }
    sessions.sort_by(|left, right| left.name.as_ref().cmp(right.name.as_ref()));
    SampledResources {
        sample: ResourceSample {
            sampled_at: reading.read_at,
            tmux_unread: reading.tmux == TmuxLayout::Unread,
            tmux_server,
            sessions,
            sessions_omitted: count(sessions_omitted),
            mimux_server,
            mimux_gui,
            system: reading.system,
        },
        baseline: SampleBaseline {
            uptime: reading.uptime,
            processes: reading
                .processes
                .iter()
                .map(|process| (process.pid, BaselineProcess::new(process)))
                .collect(),
        },
    }
}

/// The processes that own a group: each pane's process, mimux-server, and mimux-gui's.
fn group_roots(reading: &ResourceReading) -> HashMap<ProcessId, ProcessGroup> {
    let mut roots = HashMap::new();
    if let Some(tmux) = reading.tmux.reading() {
        for pane in &tmux.panes {
            roots.insert(pane.pid, ProcessGroup::Session(pane.session.clone()));
        }
    }
    for process in &reading.processes {
        if process.command.as_ref() == MIMUX_GUI_COMMAND {
            roots.insert(process.pid, ProcessGroup::MimuxGui);
        }
    }
    roots.insert(reading.mimux_server_pid, ProcessGroup::MimuxServer);
    roots
}

fn owning_group<'roots>(
    process: &ProcessReading,
    processes: &HashMap<ProcessId, &ProcessReading>,
    roots: &'roots HashMap<ProcessId, ProcessGroup>,
) -> Option<&'roots ProcessGroup> {
    let mut pid = process.pid;
    for _ in 0..ANCESTRY_DEPTH_MAX {
        if let Some(group) = roots.get(&pid) {
            return Some(group);
        }
        pid = processes.get(&pid)?.parent_pid;
    }
    None
}

/// For each process running in both readings, what the processes that ended under it since the
/// baseline had used by then, which its reaped children's time now repeats. An ended process
/// counts toward its nearest ancestor still running, which reaped it unless an ancestor between
/// them ended first.
fn counted_before_reaping(
    baseline: &SampleBaseline,
    processes: &HashMap<ProcessId, &ProcessReading>,
) -> HashMap<ProcessId, u64> {
    let runs_on = |pid: &ProcessId| {
        baseline
            .processes
            .get(pid)
            .zip(processes.get(pid))
            .is_some_and(|(previous, current)| {
                previous.started_after_boot_ticks == current.started_after_boot_ticks
            })
    };
    let mut counted = HashMap::<ProcessId, u64>::new();
    for (pid, ended) in &baseline.processes {
        if runs_on(pid) {
            continue;
        }
        let mut ancestor = ended.parent_pid;
        for _ in 0..ANCESTRY_DEPTH_MAX {
            if runs_on(&ancestor) {
                let total = counted.entry(ancestor).or_default();
                *total = total.saturating_add(ended.total_ticks());
                break;
            }
            let Some(previous) = baseline.processes.get(&ancestor) else {
                break;
            };
            ancestor = previous.parent_pid;
        }
    }
    counted
}

/// What `process` used since `baseline`: all of its time when it started after the baseline,
/// and unknown when the baseline missed it. `counted_before_reaping` is what the children it
/// reaped since had used by the baseline.
fn ticks_since_baseline(
    process: &ProcessReading,
    baseline: &SampleBaseline,
    counted_before_reaping: u64,
    ticks_per_second: u32,
) -> Option<ProcessTicks> {
    let previous = baseline
        .processes
        .get(&process.pid)
        .filter(|previous| previous.started_after_boot_ticks == process.started_after_boot_ticks);
    if let Some(previous) = previous {
        let own = process.cpu_ticks.saturating_sub(previous.cpu_ticks);
        let reaped = process
            .reaped_children_cpu_ticks
            .saturating_sub(previous.reaped_children_cpu_ticks)
            .saturating_sub(counted_before_reaping);
        return Some(ProcessTicks {
            own,
            with_reaped: own.saturating_add(reaped),
        });
    }
    let started_after_boot = Duration::from_millis(
        process
            .started_after_boot_ticks
            .saturating_mul(1000)
            .checked_div(u64::from(ticks_per_second))?,
    );
    (started_after_boot >= baseline.uptime).then(|| ProcessTicks {
        own: process.cpu_ticks,
        with_reaped: process
            .cpu_ticks
            .saturating_add(process.reaped_children_cpu_ticks),
    })
}

fn session_usages(
    reading: &ResourceReading,
    tallies: &mut HashMap<ProcessGroup, GroupTally>,
    group_share: impl Fn(&GroupTally) -> Option<CpuPercent>,
) -> Vec<SessionUsage> {
    let Some(tmux) = reading.tmux.reading() else {
        return Vec::new();
    };
    let mut panes = HashMap::<&SessionName, u32>::new();
    for pane in &tmux.panes {
        *panes.entry(&pane.session).or_default() += 1;
    }
    let mut seen = HashSet::new();
    let mut sessions = Vec::with_capacity(panes.len());
    for pane in &tmux.panes {
        if !seen.insert(&pane.session) {
            continue;
        }
        let group = ProcessGroup::Session(pane.session.clone());
        let clients = tmux
            .clients
            .iter()
            .filter(|client| !client.control && client.session.as_ref() == Some(&pane.session))
            .count();
        let (cpu, rss, processes, members) = match tallies.get_mut(&group) {
            Some(tally) => (
                group_share(tally),
                tally.rss,
                tally.processes,
                std::mem::take(&mut tally.members),
            ),
            None => (None, MemoryBytes::default(), 0, Vec::new()),
        };
        sessions.push(SessionUsage {
            name: pane.session.clone(),
            cpu,
            rss,
            processes,
            panes: panes.get(&pane.session).copied().unwrap_or_default(),
            clients: count(clients),
            top_processes: top_processes(members),
        });
    }
    sessions
}

/// Its busiest processes, then its largest, leaving out small idle ones.
fn top_processes(mut members: Vec<ProcessUsage>) -> Vec<ProcessUsage> {
    members.sort_by(|left, right| busiest_first(left.cpu, left.rss, right.cpu, right.rss));
    let mut chosen = vec![false; members.len()];
    let mut taken = 0;
    for (index, member) in members.iter().enumerate() {
        if taken == TOP_PROCESSES_BY_CPU_MAX {
            break;
        }
        if member.cpu.is_some_and(|cpu| cpu >= TOP_PROCESS_CPU_MIN) {
            chosen[index] = true;
            taken += 1;
        }
    }
    let mut by_rss = (0..members.len())
        .filter(|index| !chosen[*index] && members[*index].rss >= TOP_PROCESS_RSS_MIN)
        .collect::<Vec<_>>();
    by_rss.sort_by(|left, right| members[*right].rss.cmp(&members[*left].rss));
    for index in by_rss
        .into_iter()
        .take(TOP_PROCESSES_PER_SESSION_MAX - taken)
    {
        chosen[index] = true;
    }
    members
        .into_iter()
        .zip(chosen)
        .filter_map(|(member, chosen)| chosen.then_some(member))
        .collect()
}

fn busiest_first(
    left_cpu: Option<CpuPercent>,
    left_rss: MemoryBytes,
    right_cpu: Option<CpuPercent>,
    right_rss: MemoryBytes,
) -> std::cmp::Ordering {
    let cpu = |share: Option<CpuPercent>| share.map_or(0.0, CpuPercent::get);
    cpu(right_cpu)
        .total_cmp(&cpu(left_cpu))
        .then(right_rss.cmp(&left_rss))
}

fn count(value: usize) -> u32 {
    u32::try_from(value).unwrap_or(u32::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::resource_monitors::reading::{
        LoadAverage, TmuxClientReading, TmuxPaneReading, TmuxReading,
    };

    const TICKS_PER_SECOND: u32 = 100;

    fn process(
        pid: u32,
        parent: u32,
        command: &str,
        cpu_ticks: u64,
        rss_mib: u64,
    ) -> ProcessReading {
        ProcessReading {
            pid: ProcessId::new(pid),
            parent_pid: ProcessId::new(parent),
            started_after_boot_ticks: 100,
            command: ProcessCommand::new(command.to_owned()),
            cpu_ticks,
            reaped_children_cpu_ticks: 0,
            rss: MemoryBytes::MIB.saturating_mul(rss_mib),
            threads: 1,
        }
    }

    fn session(name: &str) -> SessionName {
        SessionName::try_new(name.to_owned()).unwrap()
    }

    fn reading(uptime_seconds: u64, processes: Vec<ProcessReading>) -> ResourceReading {
        ResourceReading {
            read_at: MonitorTime::from_unix_micros(
                i64::try_from(uptime_seconds).unwrap() * 1_000_000,
            ),
            uptime: Duration::from_secs(uptime_seconds),
            ticks_per_second: TICKS_PER_SECOND,
            processes,
            tmux: TmuxLayout::Read(TmuxReading {
                server_pid: ProcessId::new(10),
                panes: vec![
                    TmuxPaneReading {
                        session: session("work"),
                        pid: ProcessId::new(20),
                    },
                    TmuxPaneReading {
                        session: session("work"),
                        pid: ProcessId::new(21),
                    },
                    TmuxPaneReading {
                        session: session("idle"),
                        pid: ProcessId::new(30),
                    },
                ],
                clients: vec![
                    TmuxClientReading {
                        pid: ProcessId::new(50),
                        session: Some(session("work")),
                        control: false,
                    },
                    TmuxClientReading {
                        pid: ProcessId::new(51),
                        session: Some(session("work")),
                        control: true,
                    },
                ],
            }),
            mimux_server_pid: ProcessId::new(40),
            system: SystemUsage {
                cpu_count: 8,
                load_average: LoadAverage {
                    one_minute: 1.0,
                    five_minutes: 1.0,
                    fifteen_minutes: 1.0,
                },
                memory_total: MemoryBytes::GIB.saturating_mul(16),
                memory_available: MemoryBytes::GIB.saturating_mul(8),
            },
        }
    }

    fn layout(reading: &mut ResourceReading) -> &mut TmuxReading {
        let tmux = match &mut reading.tmux {
            TmuxLayout::Read(tmux) => Some(tmux),
            TmuxLayout::Absent | TmuxLayout::Unread => None,
        };
        tmux.unwrap()
    }

    #[test]
    fn a_reading_tmux_did_not_answer_keeps_its_other_figures() {
        let mut unread = reading(
            1000,
            vec![
                process(10, 1, "tmux: server", 0, 12),
                process(20, 10, "zsh", 0, 5),
                process(40, 1, "mimux-server", 0, 50),
            ],
        );
        unread.tmux = TmuxLayout::Unread;
        let sample = sample_resources(&unread, None).sample;
        assert!(sample.tmux_unread);
        assert_eq!(sample.tmux_server, None);
        assert_eq!(sample.sessions, []);
        assert_eq!(sample.mimux_server.map(|server| server.processes), Some(1));
        assert_eq!(sample.system, unread.system);
        assert!(
            !sample_resources(&reading(1000, Vec::new()), None)
                .sample
                .tmux_unread
        );
    }

    #[test]
    fn processes_belong_to_the_session_of_the_pane_they_descend_from() {
        let sampled = sample_resources(
            &reading(
                1000,
                vec![
                    process(1, 0, "systemd", 0, 10),
                    process(10, 1, "tmux: server", 0, 12),
                    process(20, 10, "zsh", 0, 5),
                    process(21, 10, "zsh", 0, 5),
                    process(22, 21, "cargo", 0, 100),
                    process(23, 22, "rustc", 0, 900),
                    process(30, 10, "zsh", 0, 5),
                    process(40, 1, "mimux-server", 0, 50),
                    process(50, 40, "tmux: client", 0, 3),
                    process(51, 40, "tmux: client", 0, 3),
                    process(60, 1, "mimux-gui", 0, 200),
                    process(61, 60, "mimux-gui", 0, 20),
                    process(70, 1, "unrelated", 0, 400),
                ],
            ),
            None,
        );
        let sample = sampled.sample;
        let names = sample
            .sessions
            .iter()
            .map(|session| session.name.as_ref())
            .collect::<Vec<_>>();
        assert_eq!(names, ["idle", "work"]);
        let work = &sample.sessions[1];
        assert_eq!(
            (work.processes, work.panes, work.clients, work.rss),
            (4, 2, 1, MemoryBytes::MIB.saturating_mul(1010))
        );
        let top = work
            .top_processes
            .iter()
            .map(|process| process.command.as_ref())
            .collect::<Vec<_>>();
        assert_eq!(top, ["rustc", "cargo"]);
        assert_eq!(sample.sessions[0].top_processes, []);
        let tmux = sample.tmux_server.unwrap();
        assert_eq!((tmux.clients, tmux.control_clients, tmux.cpu), (1, 1, None));
        let server = sample.mimux_server.unwrap();
        assert_eq!(
            (server.processes, server.rss),
            (3, MemoryBytes::MIB.saturating_mul(56))
        );
        assert_eq!(sample.mimux_gui.unwrap().processes, 2);
    }

    #[test]
    fn shares_count_own_time_and_reaped_children_since_the_baseline() {
        let first = sample_resources(
            &reading(
                1000,
                vec![
                    process(10, 1, "tmux: server", 500, 12),
                    process(20, 10, "zsh", 100, 5),
                    process(22, 20, "cargo", 1000, 100),
                    process(23, 22, "rustc", 300, 900),
                ],
            ),
            None,
        );
        let mut cargo = process(22, 20, "cargo", 1100, 100);
        // rustc ran 200 more ticks before it exited and cargo reaped it.
        cargo.reaped_children_cpu_ticks = 500;
        let mut late = process(24, 22, "rustc", 50, 300);
        late.started_after_boot_ticks = 100_500;
        let second = sample_resources(
            &reading(
                1010,
                vec![
                    process(10, 1, "tmux: server", 510, 12),
                    process(20, 10, "zsh", 100, 5),
                    cargo,
                    late,
                ],
            ),
            Some(&first.baseline),
        );
        let work = second
            .sample
            .sessions
            .iter()
            .find(|session| session.name.as_ref() == "work")
            .unwrap();
        // 100 ticks of cargo, 200 of the reaped rustc, and 50 of the new one over 10 seconds.
        assert_eq!(work.cpu, CpuPercent::try_new(35.0).ok());
        let shares = work
            .top_processes
            .iter()
            .map(|process| (process.command.as_ref(), process.cpu))
            .collect::<Vec<_>>();
        assert_eq!(
            shares,
            [
                ("cargo", CpuPercent::try_new(10.0).ok()),
                ("rustc", CpuPercent::try_new(5.0).ok())
            ]
        );
        assert_eq!(
            second.sample.tmux_server.unwrap().cpu,
            CpuPercent::try_new(1.0).ok()
        );
    }

    #[test]
    fn processes_bring_only_their_time_since_the_baseline_to_a_new_session() {
        let first = sample_resources(
            &reading(
                1000,
                vec![
                    process(10, 1, "tmux: server", 0, 12),
                    process(20, 10, "zsh", 400, 5),
                    process(21, 10, "zsh", 100, 5),
                    process(22, 21, "cargo", 9000, 100),
                    process(30, 10, "zsh", 300, 5),
                ],
            ),
            None,
        );
        let mut moved = reading(
            1010,
            vec![
                process(10, 1, "tmux: server", 0, 12),
                process(21, 10, "zsh", 100, 5),
                process(22, 21, "cargo", 9100, 100),
                process(30, 10, "zsh", 350, 5),
            ],
        );
        // Pane 21 joined session idle, and pane 20 exited, reaped by the tmux server.
        let tmux = layout(&mut moved);
        tmux.panes.retain(|pane| pane.pid != ProcessId::new(20));
        tmux.panes
            .iter_mut()
            .find(|pane| pane.pid == ProcessId::new(21))
            .unwrap()
            .session = session("idle");
        tmux.panes.push(TmuxPaneReading {
            session: session("work"),
            pid: ProcessId::new(23),
        });
        moved.processes.push(process(23, 10, "zsh", 0, 5));
        let second = sample_resources(&moved, Some(&first.baseline));
        let shares = second
            .sample
            .sessions
            .iter()
            .map(|session| (session.name.as_ref(), session.cpu))
            .collect::<Vec<_>>();
        // Cargo's 100 ticks and zsh's 50 over 10 seconds.
        assert_eq!(
            shares,
            [
                ("idle", CpuPercent::try_new(15.0).ok()),
                ("work", Some(CpuPercent::ZERO)),
            ]
        );
    }

    #[test]
    fn a_busy_box_keeps_its_busiest_and_largest_sessions() {
        let mut busy = reading(1000, Vec::new());
        let tmux = layout(&mut busy);
        tmux.panes = (0..70)
            .map(|index| TmuxPaneReading {
                session: session(&format!("s{index:02}")),
                pid: ProcessId::new(100 + index),
            })
            .collect();
        busy.processes = (0..70)
            .map(|index| process(100 + index, 10, "zsh", 0, u64::from(index)))
            .collect();
        let sample = sample_resources(&busy, None).sample;
        assert_eq!(sample.sessions.len(), SESSIONS_PER_SAMPLE_MAX);
        assert_eq!(sample.sessions_omitted, 6);
        assert_eq!(sample.sessions[0].name.as_ref(), "s06");
    }
}
