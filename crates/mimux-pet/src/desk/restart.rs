//! Restarting the running pet on the installed build, as an update does. The pet holding the
//! single-instance lock is stopped the way a signal stops it, then started again from its own
//! arguments and environment, so a restart from a terminal, an agent, or another box over SSH
//! still reaches his desktop session, and a hidden pet stays hidden.

use std::{
    ffi::OsString,
    fs::{self, File},
    io::Read,
    os::unix::{ffi::OsStrExt, fs::MetadataExt},
    path::{Path, PathBuf},
    thread,
    time::{Duration, Instant},
};

use anyhow::Context;
use mimux_client::local_server::pet_control::MONITOR_WAKE_NOTICE;
use rustix::{
    io::Errno,
    process::{Pid, Signal, kill_process},
};

use super::launch::{
    PetStart, hidden_flag_path, hide_in, lock_path, runtime_directory, spawn_detached_pet,
};
use crate::{FrameSize, lock_file::take_exclusive_lock};

const PROC_LOCKS_PATH: &str = "/proc/locks";
const PET_COMMAND: &str = "pet";
/// Far larger than any command line or environment a desktop session gives.
const PROCESS_FILE_BYTES_MAX: u64 = 1024 * 1024;
const LOCKS_BYTES_MAX: u64 = 4 * 1024 * 1024;
const STOP_TIMEOUT: Duration = Duration::from_secs(10);
const STOP_POLL_INTERVAL: Duration = Duration::from_millis(50);
const NEXT_LOGIN_NOTICE: &str = "No graphical session runs, so Clawd will start at the next login.";

/// The pet that holds the single-instance lock, as its process was started.
pub struct RunningPet {
    directory: PathBuf,
    pid: Pid,
    arguments: Vec<OsString>,
    environment: Vec<(OsString, OsString)>,
}

impl RunningPet {
    /// The command line it runs, its program name first.
    pub fn arguments(&self) -> &[OsString] {
        &self.arguments
    }
}

/// The pet that holds the lock, or `None` while none runs. A holder that is not a `pet` command,
/// such as a `show` checking for one, is no pet to restart.
pub fn running_pet() -> anyhow::Result<Option<RunningPet>> {
    let directory = runtime_directory()?;
    if let Some(pet) = running_pet_in(&directory)? {
        return Ok(Some(pet));
    }
    // A first update can find the previous build holding its lock under the old name.
    running_pet_in(&directory.with_file_name("clawd-stage"))
}

fn running_pet_in(directory: &Path) -> anyhow::Result<Option<RunningPet>> {
    let lock = lock_path(directory);
    let metadata = match fs::metadata(&lock) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => {
            return Err(error).with_context(|| format!("could not read {}", lock.display()));
        }
    };
    let locks = read_bounded(Path::new(PROC_LOCKS_PATH), LOCKS_BYTES_MAX)?;
    let device = (
        rustix::fs::major(metadata.dev()),
        rustix::fs::minor(metadata.dev()),
    );
    let Some(pid) = lock_holder(&String::from_utf8_lossy(&locks), device, metadata.ino())
        .and_then(|pid| i32::try_from(pid).ok())
        .and_then(Pid::from_raw)
    else {
        return Ok(None);
    };
    let process = Path::new("/proc").join(pid.as_raw_nonzero().to_string());
    let arguments = split_nul(&read_bounded(
        &process.join("cmdline"),
        PROCESS_FILE_BYTES_MAX,
    )?);
    if arguments.get(1).map(OsString::as_os_str) != Some(PET_COMMAND.as_ref()) {
        return Ok(None);
    }
    let environment = split_nul(&read_bounded(
        &process.join("environ"),
        PROCESS_FILE_BYTES_MAX,
    )?)
    .into_iter()
    .filter_map(|entry| {
        let (name, value) = entry
            .as_bytes()
            .split_at(entry.as_bytes().iter().position(|byte| *byte == b'=')?);
        Some((
            OsString::from(std::ffi::OsStr::from_bytes(name)),
            OsString::from(std::ffi::OsStr::from_bytes(&value[1..])),
        ))
    })
    .collect();
    Ok(Some(RunningPet {
        directory: directory.to_owned(),
        pid,
        arguments,
        environment,
    }))
}

/// Stops `pet` and starts this build in its place with `size`, hiding it again when it
/// was hidden. A build that cannot show Clawd yet, as while no monitor is on or after his
/// session ended, is reported rather than failed, so an update goes on.
pub fn restart(pet: &RunningPet, size: FrameSize) -> anyhow::Result<()> {
    let runtime_directory = runtime_directory()?;
    let was_hidden = hidden_flag_path(&pet.directory).exists();
    signal_stop(pet.pid)?;
    wait_for_stop(&lock_path(&pet.directory))?;
    match spawn_detached_pet(size, &runtime_directory, Some(&pet.environment))? {
        PetStart::Shown => {}
        PetStart::WaitingForMonitor => println!("{MONITOR_WAKE_NOTICE}"),
        PetStart::NoSession(_) => println!("{NEXT_LOGIN_NOTICE}"),
    }
    if was_hidden {
        hide_in(&runtime_directory)?;
    }
    Ok(())
}

/// Asks the pet `pid` to stop the way a signal stops it. A pet that exited since it was found,
/// as one quit from its menu meanwhile, needs no signal.
fn signal_stop(pid: Pid) -> anyhow::Result<()> {
    match kill_process(pid, Signal::TERM) {
        Ok(()) | Err(Errno::SRCH) => Ok(()),
        Err(error) => Err(error).context("could not stop the running Clawd"),
    }
}

/// Waits until the stopped pet has let go of the lock, which it does as it exits.
fn wait_for_stop(lock: &Path) -> anyhow::Result<()> {
    let deadline = Instant::now() + STOP_TIMEOUT;
    loop {
        if take_exclusive_lock(lock)?.is_some() {
            return Ok(());
        }
        anyhow::ensure!(
            Instant::now() < deadline,
            "the running Clawd did not stop within {} seconds",
            STOP_TIMEOUT.as_secs()
        );
        thread::sleep(STOP_POLL_INTERVAL);
    }
}

/// The process holding the `flock` on the file at `device` and `inode`, from `/proc/locks`.
/// Waiters, marked `->`, hold nothing.
fn lock_holder(locks: &str, (major, minor): (u32, u32), inode: u64) -> Option<u32> {
    locks.lines().find_map(|line| {
        let fields: Vec<&str> = line.split_whitespace().collect();
        let [_, "FLOCK", _, _, pid, file, ..] = fields.as_slice() else {
            return None;
        };
        let mut parts = file.split(':');
        let file_major = u32::from_str_radix(parts.next()?, 16).ok()?;
        let file_minor = u32::from_str_radix(parts.next()?, 16).ok()?;
        let file_inode = parts.next()?.parse::<u64>().ok()?;
        ((file_major, file_minor, file_inode) == (major, minor, inode))
            .then(|| pid.parse().ok())
            .flatten()
    })
}

fn split_nul(bytes: &[u8]) -> Vec<OsString> {
    bytes
        .split(|byte| *byte == 0)
        .filter(|part| !part.is_empty())
        .map(|part| OsString::from(std::ffi::OsStr::from_bytes(part)))
        .collect()
}

fn read_bounded(path: &Path, bytes_max: u64) -> anyhow::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    File::open(path)
        .and_then(|file| file.take(bytes_max).read_to_end(&mut bytes))
        .with_context(|| format!("could not read {}", path.display()))?;
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOCKS: &str = "\
1: POSIX  ADVISORY  WRITE 516773 103:05:51134386 1073741824 1073742335
119: FLOCK  ADVISORY  WRITE 1133279 00:3f:23320 0 EOF
119: -> FLOCK  ADVISORY  WRITE 1200000 00:3f:23320 0 EOF
120: FLOCK  ADVISORY  WRITE 4242 00:3f:99 0 EOF
";

    #[test]
    fn the_holder_of_the_files_flock_is_found_and_waiters_are_passed_over() {
        assert_eq!(lock_holder(LOCKS, (0, 0x3f), 23320), Some(1_133_279));
        assert_eq!(lock_holder(LOCKS, (0, 0x3f), 99), Some(4242));
        assert_eq!(lock_holder(LOCKS, (0, 0x40), 23320), None);
        assert_eq!(
            lock_holder(LOCKS, (0x103, 5), 51_134_386),
            None,
            "a POSIX lock is no pet's"
        );
    }

    #[test]
    fn a_pet_that_exited_before_its_signal_counts_as_stopped() -> anyhow::Result<()> {
        // Above the kernel's largest process ID, so no process has it and none is signalled.
        let gone = Pid::from_raw(i32::MAX).context("a positive process ID")?;

        signal_stop(gone)
    }

    #[test]
    fn a_command_line_splits_at_each_nul() {
        assert_eq!(
            split_nul(b"mimux-pet\0pet\0--look\0radio\0"),
            ["mimux-pet", "pet", "--look", "radio"].map(OsString::from)
        );
    }
}
