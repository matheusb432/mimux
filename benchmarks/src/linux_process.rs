//! Linux process-tree resource measurements for custom benchmark reports.

use std::{collections::BTreeSet, fs};

use anyhow::{Context as _, Result};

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
            page_size: page_size()?,
        })
    }

    /// Reads the current resident bytes across the process tree.
    ///
    /// # Errors
    ///
    /// Returns an error when the root process or its procfs measurements cannot be read.
    pub fn rss_bytes(&self) -> Result<u64> {
        self.pids()?.into_iter().try_fold(0_u64, |total, pid| {
            let Some(statm) = self
                .read_process_file(pid, "statm")
                .with_context(|| format!("reading RSS for process {pid}"))?
            else {
                return Ok(total);
            };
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
            let Some(status) = self
                .read_process_file(pid, "status")
                .with_context(|| format!("reading memory high-water mark for process {pid}"))?
            else {
                return Ok(total);
            };
            let high_water_kib = status
                .lines()
                .find_map(|line| line.strip_prefix("VmHWM:"))
                .and_then(|value| value.split_whitespace().next());
            // An exited child that its parent has not reaped yet has no memory to report.
            let high_water_kib = match high_water_kib {
                Some(value) => value
                    .parse::<u64>()
                    .context("parsing process memory high-water mark")?,
                None if pid != self.root_pid => return Ok(total),
                None => anyhow::bail!("process status omitted VmHWM"),
            };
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
                let tasks = match fs::read_dir(format!("/proc/{pid}/task")) {
                    Ok(value) => value,
                    Err(error)
                        if error.kind() == std::io::ErrorKind::NotFound && pid != self.root_pid =>
                    {
                        return Ok(process_total);
                    }
                    Err(error) => {
                        return Err(error)
                            .with_context(|| format!("reading threads for process {pid}"));
                    }
                };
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

    /// Reads `/proc/<pid>/<name>`, or `None` when a process other than the root has ended since
    /// `pids` listed it.
    fn read_process_file(&self, pid: u32, name: &str) -> std::io::Result<Option<String>> {
        match fs::read_to_string(format!("/proc/{pid}/{name}")) {
            Ok(contents) => Ok(Some(contents)),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound && pid != self.root_pid => {
                Ok(None)
            }
            Err(error) => Err(error),
        }
    }

    fn pids(&self) -> Result<BTreeSet<u32>> {
        let mut included = BTreeSet::new();
        let mut pending = vec![self.root_pid];
        while let Some(pid) = pending.pop() {
            if !included.insert(pid) {
                continue;
            }
            let tasks_path = format!("/proc/{pid}/task");
            let tasks = match fs::read_dir(&tasks_path) {
                Ok(value) => value,
                Err(error)
                    if error.kind() == std::io::ErrorKind::NotFound && pid != self.root_pid =>
                {
                    included.remove(&pid);
                    continue;
                }
                Err(error) => {
                    return Err(error)
                        .with_context(|| format!("reading process threads from {tasks_path}"));
                }
            };
            for task in tasks {
                let children = match fs::read_to_string(task?.path().join("children")) {
                    Ok(children) => children,
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                    Err(error) => return Err(error).context("reading thread children"),
                };
                pending.extend(
                    children
                        .split_whitespace()
                        .map(str::parse::<u32>)
                        .collect::<std::result::Result<Vec<_>, _>>()
                        .context("parsing child process ID")?,
                );
            }
        }
        Ok(included)
    }
}

#[cfg(unix)]
fn page_size() -> Result<u64> {
    // SAFETY: sysconf is read-only and this name returns scalar process configuration.
    let value = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
    anyhow::ensure!(value > 0, "could not read Linux page size");
    u64::try_from(value).context("Linux page size does not fit u64")
}

#[cfg(not(unix))]
fn page_size() -> Result<u64> {
    anyhow::bail!("process-tree measurements require Linux /proc")
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use std::{
        process::Command,
        sync::mpsc,
        thread,
        time::{Duration, Instant},
    };

    use super::ProcessTree;

    #[test]
    fn includes_children_spawned_by_worker_threads() {
        let (spawned, process) = mpsc::sync_channel(1);
        let (release, released) = mpsc::sync_channel(1);
        let worker = thread::spawn(move || {
            let mut child = Command::new("sleep").arg("10").spawn().unwrap();
            spawned.send(child.id()).unwrap();
            let _ = released.recv_timeout(Duration::from_secs(5));
            let _ = child.kill();
            child.wait().unwrap();
        });
        let child = process.recv_timeout(Duration::from_secs(5)).unwrap();
        let pids = ProcessTree::new(std::process::id()).unwrap().pids();
        release.send(()).unwrap();
        worker.join().unwrap();
        assert!(pids.unwrap().contains(&child));
    }

    #[test]
    fn measures_a_tree_holding_an_exited_child_that_is_not_reaped_yet() {
        let mut child = Command::new("true").spawn().unwrap();
        let stat = format!("/proc/{}/stat", child.id());
        let deadline = Instant::now() + Duration::from_secs(5);
        while !std::fs::read_to_string(&stat).is_ok_and(|stat| stat.contains(") Z ")) {
            assert!(Instant::now() < deadline, "the child did not exit");
            thread::sleep(Duration::from_millis(5));
        }
        let tree = ProcessTree::new(std::process::id()).unwrap();

        let measurements = (
            tree.rss_bytes(),
            tree.high_water_rss_bytes(),
            tree.cpu_time_ns(),
        );

        child.wait().unwrap();
        let (rss, high_water, cpu) = measurements;
        assert!(rss.unwrap() > 0);
        assert!(high_water.unwrap() > 0);
        assert!(cpu.unwrap() > 0);
    }
}
