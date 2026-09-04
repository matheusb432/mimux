//! Linux process-tree resource measurements for custom benchmark reports.

use std::{collections::BTreeSet, fs};

use anyhow::{Context as _, Result, ensure};

#[derive(Clone, Copy)]
pub struct ProcessTree {
    root_pid: u32,
    page_size: u64,
}

impl ProcessTree {
    /// Creates a process-tree reader rooted at `root_pid`.
    ///
    /// # Errors
    ///
    /// Returns an error when the Linux page size cannot be read.
    pub fn new(root_pid: u32) -> Result<Self> {
        Ok(Self {
            root_pid,
            page_size: system_configuration(libc::_SC_PAGESIZE, "page size")?,
        })
    }

    /// Reads the current resident bytes across the process tree.
    ///
    /// # Errors
    ///
    /// Returns an error when the root process or its procfs measurements cannot be read.
    pub fn rss_bytes(&self) -> Result<u64> {
        self.pids()?.into_iter().try_fold(0_u64, |total, pid| {
            let statm = fs::read_to_string(format!("/proc/{pid}/statm"))
                .with_context(|| format!("reading RSS for process {pid}"))?;
            let rss_pages = statm
                .split_whitespace()
                .nth(1)
                .context("process statm omitted RSS")?
                .parse::<u64>()
                .context("parsing process RSS pages")?;
            Ok(total.saturating_add(rss_pages.saturating_mul(self.page_size)))
        })
    }

    /// Reads the sum of process high-water RSS values across the process tree.
    ///
    /// # Errors
    ///
    /// Returns an error when the root process or its procfs measurements cannot be read.
    pub fn high_water_rss_bytes(&self) -> Result<u64> {
        self.pids()?.into_iter().try_fold(0_u64, |total, pid| {
            let status = fs::read_to_string(format!("/proc/{pid}/status"))
                .with_context(|| format!("reading memory high-water mark for process {pid}"))?;
            let high_water_kib = status
                .lines()
                .find_map(|line| line.strip_prefix("VmHWM:"))
                .and_then(|value| value.split_whitespace().next())
                .context("process status omitted VmHWM")?
                .parse::<u64>()
                .context("parsing process memory high-water mark")?;
            Ok(total.saturating_add(high_water_kib.saturating_mul(1_024)))
        })
    }

    /// Reads scheduled CPU nanoseconds across every thread in the process tree.
    ///
    /// # Errors
    ///
    /// Returns an error when the root process or its procfs measurements cannot be read.
    pub fn cpu_time_ns(&self) -> Result<u64> {
        self.pids()?
            .into_iter()
            .try_fold(0_u64, |process_total, pid| {
                let tasks = fs::read_dir(format!("/proc/{pid}/task"))
                    .with_context(|| format!("reading threads for process {pid}"))?;
                let mut total = process_total;
                for task in tasks {
                    let task = task.context("reading a process thread entry")?;
                    let schedstat = match fs::read_to_string(task.path().join("schedstat")) {
                        Ok(value) => value,
                        Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                        Err(error) => return Err(error).context("reading process thread CPU time"),
                    };
                    let runtime_ns = schedstat
                        .split_whitespace()
                        .next()
                        .context("thread schedstat omitted runtime")?
                        .parse::<u64>()
                        .context("parsing thread CPU time")?;
                    total = total.saturating_add(runtime_ns);
                }
                Ok(total)
            })
    }

    fn pids(&self) -> Result<BTreeSet<u32>> {
        let mut included = BTreeSet::new();
        let mut pending = vec![self.root_pid];
        while let Some(pid) = pending.pop() {
            if !included.insert(pid) {
                continue;
            }
            let children_path = format!("/proc/{pid}/task/{pid}/children");
            let children = match fs::read_to_string(&children_path) {
                Ok(value) => value,
                Err(error)
                    if error.kind() == std::io::ErrorKind::NotFound && pid != self.root_pid =>
                {
                    continue;
                }
                Err(error) => {
                    return Err(error)
                        .with_context(|| format!("reading process children from {children_path}"));
                }
            };
            for child in children.split_whitespace() {
                pending.push(child.parse::<u32>().context("parsing child process ID")?);
            }
        }
        Ok(included)
    }
}

fn system_configuration(name: libc::c_int, label: &str) -> Result<u64> {
    // SAFETY: sysconf is read-only and this name returns scalar process configuration.
    let value = unsafe { libc::sysconf(name) };
    ensure!(value > 0, "could not read Linux {label}");
    u64::try_from(value).with_context(|| format!("Linux {label} does not fit u64"))
}
