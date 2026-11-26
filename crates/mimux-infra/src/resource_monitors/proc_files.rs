//! Reads process, load, and memory figures from Linux `/proc` text.

use std::{io::Read as _, path::Path, time::Duration};

use anyhow::Context as _;
use mimux_models::resource_monitors::{
    MemoryBytes, ProcessCommand, ProcessId,
    reading::{LoadAverage, ProcessReading},
};

/// Bounds one scan on a machine running an unusual number of processes.
const PROCESSES_READ_MAX: usize = 32_768;
/// `/proc/<pid>/stat` is one line of a few hundred bytes.
const STAT_BYTES_MAX: u64 = 4096;
const SYSTEM_FILE_BYTES_MAX: u64 = 64 * 1024;

/// The kernel's units for process times and memory, and its online CPUs.
#[derive(Clone, Copy, Debug)]
pub(super) struct KernelConstants {
    pub(super) ticks_per_second: u32,
    pub(super) page_size: u64,
    pub(super) cpu_count: u32,
}

impl KernelConstants {
    /// `None` where there is no `/proc` to read.
    #[cfg(target_os = "linux")]
    pub(super) fn read() -> Option<Self> {
        let value = |name| {
            // SAFETY: sysconf only reads scalar process configuration.
            let value = unsafe { libc::sysconf(name) };
            u64::try_from(value).ok().filter(|value| *value > 0)
        };
        Some(Self {
            ticks_per_second: u32::try_from(value(libc::_SC_CLK_TCK)?).ok()?,
            page_size: value(libc::_SC_PAGESIZE)?,
            cpu_count: u32::try_from(value(libc::_SC_NPROCESSORS_ONLN)?).ok()?,
        })
    }

    #[cfg(not(target_os = "linux"))]
    pub(super) const fn read() -> Option<Self> {
        None
    }
}

#[derive(Debug)]
pub(super) struct ProcFiles {
    pub(super) uptime: Duration,
    pub(super) processes: Vec<ProcessReading>,
    pub(super) load_average: LoadAverage,
    pub(super) memory_total: MemoryBytes,
    pub(super) memory_available: MemoryBytes,
}

/// Reads every process under `proc_root` and the system's load and memory, skipping processes
/// that exit during the scan.
pub(super) fn read(proc_root: &Path, kernel: KernelConstants) -> anyhow::Result<ProcFiles> {
    let uptime = parse_uptime(&read_bounded(&proc_root.join("uptime"))?)
        .context("/proc/uptime has an unexpected form")?;
    let mut processes = Vec::new();
    let mut stat = Vec::new();
    let entries =
        std::fs::read_dir(proc_root).with_context(|| format!("listing {}", proc_root.display()))?;
    for entry in entries {
        if processes.len() == PROCESSES_READ_MAX {
            break;
        }
        let Ok(entry) = entry else {
            continue;
        };
        if !entry
            .file_name()
            .to_str()
            .is_some_and(|name| name.bytes().all(|byte| byte.is_ascii_digit()))
        {
            continue;
        }
        stat.clear();
        let read = std::fs::File::open(entry.path().join("stat"))
            .and_then(|file| file.take(STAT_BYTES_MAX).read_to_end(&mut stat));
        // A process may give itself a name that is not UTF-8.
        if read.is_ok()
            && let Some(process) =
                parse_process_stat(&String::from_utf8_lossy(&stat), kernel.page_size)
        {
            processes.push(process);
        }
    }
    let load_average = parse_load_average(&read_bounded(&proc_root.join("loadavg"))?)
        .context("/proc/loadavg has an unexpected form")?;
    let (memory_total, memory_available) = parse_memory(&read_bounded(&proc_root.join("meminfo"))?)
        .context("/proc/meminfo has an unexpected form")?;
    Ok(ProcFiles {
        uptime,
        processes,
        load_average,
        memory_total,
        memory_available,
    })
}

fn read_bounded(path: &Path) -> anyhow::Result<String> {
    let mut text = String::new();
    std::fs::File::open(path)
        .and_then(|file| file.take(SYSTEM_FILE_BYTES_MAX).read_to_string(&mut text))
        .with_context(|| format!("reading {}", path.display()))?;
    Ok(text)
}

/// Reads `pid (comm) state ppid …`, whose command name may hold spaces and parentheses.
fn parse_process_stat(stat: &str, page_size: u64) -> Option<ProcessReading> {
    let (pid, rest) = stat.split_once(" (")?;
    let (command, fields) = rest.rsplit_once(") ")?;
    let fields = fields.split_ascii_whitespace().collect::<Vec<_>>();
    let field = |index: usize| fields.get(index).copied();
    let count = |index: usize| field(index)?.parse::<u64>().ok();
    // The kernel prints children's times and resident pages as signed numbers.
    let signed = |index: usize| {
        field(index)?
            .parse::<i64>()
            .ok()
            .map(|value| u64::try_from(value).unwrap_or(0))
    };
    Some(ProcessReading {
        pid: ProcessId::new(pid.parse().ok()?),
        parent_pid: ProcessId::new(field(1)?.parse().ok()?),
        started_after_boot_ticks: count(19)?,
        command: ProcessCommand::new(command.to_owned()),
        cpu_ticks: count(11)?.saturating_add(count(12)?),
        reaped_children_cpu_ticks: signed(13)?.saturating_add(signed(14)?),
        rss: MemoryBytes::new(signed(21)?.saturating_mul(page_size)),
        threads: field(17)?.parse().ok()?,
    })
}

fn parse_uptime(text: &str) -> Option<Duration> {
    let seconds = text.split_ascii_whitespace().next()?.parse::<f64>().ok()?;
    Duration::try_from_secs_f64(seconds).ok()
}

fn parse_load_average(text: &str) -> Option<LoadAverage> {
    let mut loads = text.split_ascii_whitespace().map(|load| {
        load.parse::<f32>()
            .ok()
            .filter(|load| load.is_finite() && *load >= 0.0)
    });
    Some(LoadAverage {
        one_minute: loads.next()??,
        five_minutes: loads.next()??,
        fifteen_minutes: loads.next()??,
    })
}

/// `MemTotal` and `MemAvailable`, which the kernel prints in KiB.
fn parse_memory(text: &str) -> Option<(MemoryBytes, MemoryBytes)> {
    let field = |name: &str| {
        let kib = text
            .lines()
            .find_map(|line| line.strip_prefix(name)?.strip_prefix(':'))?
            .split_ascii_whitespace()
            .next()?
            .parse::<u64>()
            .ok()?;
        Some(MemoryBytes::KIB.saturating_mul(kib))
    };
    Some((field("MemTotal")?, field("MemAvailable")?))
}

#[cfg(test)]
mod tests {
    use super::*;

    const KERNEL: KernelConstants = KernelConstants {
        ticks_per_second: 100,
        page_size: 4096,
        cpu_count: 8,
    };

    #[test]
    fn process_stats_keep_command_names_with_spaces_and_parentheses() {
        let process = parse_process_stat(
            "5563 (tmux: server (x)) S 1 5563 5563 0 -1 4194560 100 0 0 0 1200 300 40 -1 20 0 2 0 777 1000 2871 18446744073709551615\n",
            4096,
        )
        .unwrap();
        assert_eq!(process.pid, ProcessId::new(5563));
        assert_eq!(process.parent_pid, ProcessId::new(1));
        assert_eq!(process.command.as_ref(), "tmux: server (x)");
        assert_eq!(process.cpu_ticks, 1500);
        assert_eq!(process.reaped_children_cpu_ticks, 40);
        assert_eq!(process.threads, 2);
        assert_eq!(process.started_after_boot_ticks, 777);
        assert_eq!(process.rss, MemoryBytes::new(2871 * 4096));
        assert!(parse_process_stat("12 (zsh) S 1 2 3", 4096).is_none());
        assert!(parse_process_stat("", 4096).is_none());
    }

    #[test]
    fn system_files_yield_load_memory_and_uptime() {
        assert_eq!(
            parse_load_average("2.53 1.86 2.30 2/2278 4145058\n"),
            Some(LoadAverage {
                one_minute: 2.53,
                five_minutes: 1.86,
                fifteen_minutes: 2.3,
            })
        );
        assert_eq!(parse_load_average("2.53 nan 1\n"), None);
        assert_eq!(
            parse_memory(
                "MemTotal:       32645908 kB\nMemFree: 1 kB\nMemAvailable:   24716868 kB\n"
            ),
            Some((
                MemoryBytes::KIB.saturating_mul(32_645_908),
                MemoryBytes::KIB.saturating_mul(24_716_868)
            ))
        );
        assert_eq!(parse_memory("MemTotal: 1 kB\n"), None);
        assert_eq!(
            parse_uptime("12345.67 98765.43\n"),
            Some(Duration::from_millis(12_345_670))
        );
    }

    #[test]
    fn a_scan_reads_every_numbered_process_and_skips_the_rest() {
        let proc_root = tempfile::tempdir().unwrap();
        let write = |path: &str, text: &str| {
            let path = proc_root.path().join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        };
        write("uptime", "1000.50 4000.00\n");
        write("loadavg", "0.50 0.25 0.10 1/100 200\n");
        write("meminfo", "MemTotal: 2048 kB\nMemAvailable: 1024 kB\n");
        write(
            "1/stat",
            "1 (systemd) S 0 1 1 0 -1 0 0 0 0 0 10 5 0 0 20 0 1 0 1 0 100 0\n",
        );
        write(
            "42/stat",
            "42 (cargo) R 1 42 42 0 -1 0 0 0 0 0 300 100 50 0 20 0 8 0 9000 0 2560 0\n",
        );
        write(
            "self/stat",
            "43 (self) R 1 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 1 0 1 0 1 0\n",
        );
        write("77/stat", "garbage");
        std::fs::create_dir_all(proc_root.path().join("78")).unwrap();
        let files = read(proc_root.path(), KERNEL).unwrap();
        let mut pids = files
            .processes
            .iter()
            .map(|process| process.pid.get())
            .collect::<Vec<_>>();
        pids.sort_unstable();
        assert_eq!(pids, [1, 42]);
        assert_eq!(files.uptime, Duration::from_millis(1_000_500));
        assert_eq!(files.memory_available, MemoryBytes::MIB);
        assert_eq!(files.load_average.one_minute, 0.5);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn this_machine_s_proc_reads_this_process() {
        let kernel = KernelConstants::read().unwrap();
        let files = read(Path::new("/proc"), kernel).unwrap();
        let own = ProcessId::new(std::process::id());
        let process = files
            .processes
            .iter()
            .find(|process| process.pid == own)
            .unwrap();
        assert!(process.rss > MemoryBytes::default());
        assert!(files.memory_total >= files.memory_available);
    }
}
