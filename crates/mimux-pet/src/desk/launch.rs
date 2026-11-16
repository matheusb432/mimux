//! Starting, showing, and hiding the pet from the command line. `show` and `hide` steer a running
//! pet through files in the runtime directory; a second pet exits on the single-instance lock, and
//! a new launch waits for the pet's first frame, or for its report of why it cannot show one yet,
//! before it returns.

use std::{
    ffi::OsString,
    fs::{self, DirBuilder, File, OpenOptions},
    io::{ErrorKind, Read, Write},
    os::unix::{
        fs::{DirBuilderExt, OpenOptionsExt},
        process::CommandExt,
    },
    path::{Path, PathBuf},
    process::{Child, Stdio},
    sync::{Arc, atomic::AtomicBool},
    thread,
    time::{Duration, Instant},
};

use anyhow::Context;
use mimux_client::local_server::pet_control::MONITOR_WAKE_NOTICE;
use rustix::{
    event::{PollFd, PollFlags, Timespec, poll},
    fs::OFlags,
    io::Errno,
};
use signal_hook::consts::{SIGHUP, SIGINT, SIGTERM};

use super::{LOG_FILE_NAME, RUNTIME_DIRECTORY_NAME, window::DeskWindow};
use crate::{
    FrameSize, executable,
    lock_file::{HeldLock, take_exclusive_lock},
};

const HIDDEN_FLAG_NAME: &str = "desk-hidden";
const LOCK_FILE_NAME: &str = "desk.lock";
const PREVIOUS_LOG_FILE_NAME: &str = "desk.log.1";
const SHOW_REQUEST_NAME: &str = "desk-show";
const STARTUP_TIMEOUT: Duration = Duration::from_secs(10);
const EXIT_POLL_INTERVAL: Duration = Duration::from_millis(20);
const STARTUP_LOG_BYTES_MAX: u64 = 8192;

/// What a pet tells the launch waiting on it, as one byte on its standard output.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum StartupReport {
    /// His first frame reached the X server, or another pet already runs.
    Shown,
    /// No monitor is on, so he waits for one to wake before he opens his windows.
    WaitingForMonitor,
    /// No graphical session serves his display, so he exits.
    NoSession,
}

impl StartupReport {
    const fn byte(self) -> u8 {
        match self {
            Self::Shown => b'R',
            Self::WaitingForMonitor => b'W',
            Self::NoSession => b'N',
        }
    }

    fn from_byte(byte: u8) -> Option<Self> {
        [Self::Shown, Self::WaitingForMonitor, Self::NoSession]
            .into_iter()
            .find(|report| report.byte() == byte)
    }
}

/// How a detached pet's launch ended.
pub(super) enum PetStart {
    Shown,
    /// Clawd runs, and opens his windows once a monitor wakes.
    WaitingForMonitor,
    /// Clawd exited, as no graphical session serves his display; the error holds his log.
    NoSession(anyhow::Error),
}

/// Removes the hidden flag and shows the pet, starting a detached one unless a pet holds the lock.
pub fn show(size: FrameSize) -> anyhow::Result<()> {
    let runtime_directory = runtime_directory()?;
    request_show(&runtime_directory)?;
    if is_pet_running(&lock_path(&runtime_directory))? {
        return Ok(());
    }
    match spawn_detached_pet(size, &runtime_directory, None)? {
        PetStart::Shown => Ok(()),
        PetStart::WaitingForMonitor => {
            println!("{MONITOR_WAKE_NOTICE}");
            Ok(())
        }
        PetStart::NoSession(error) => Err(error),
    }
}

pub(super) fn request_show(runtime_directory: &Path) -> anyhow::Result<()> {
    remove_file_if_present(&hidden_flag_path(runtime_directory))?;
    fs::write(runtime_directory.join(SHOW_REQUEST_NAME), b"")
        .context("could not request showing Clawd")
}

pub fn hide() -> anyhow::Result<()> {
    hide_in(&runtime_directory()?)
}

pub(super) fn hide_in(runtime_directory: &Path) -> anyhow::Result<()> {
    remove_file_if_present(&runtime_directory.join(SHOW_REQUEST_NAME))?;
    let hidden_flag = hidden_flag_path(runtime_directory);
    fs::write(&hidden_flag, b"")
        .with_context(|| format!("could not write {}", hidden_flag.display()))
}

fn remove_file_if_present(path: &Path) -> anyhow::Result<()> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error).with_context(|| format!("could not remove {}", path.display())),
    }
}

/// Returns the held lock, or `None` when another pet already holds it.
pub(super) fn take_single_instance_lock(lock_path: &Path) -> anyhow::Result<Option<HeldLock>> {
    take_exclusive_lock(lock_path)
}

/// Sets a flag on a stop signal, so the loop ends instead of the process.
pub(super) fn watch_stop_signals() -> anyhow::Result<Arc<AtomicBool>> {
    let is_stopping = Arc::new(AtomicBool::new(false));
    for signal in [SIGHUP, SIGINT, SIGTERM] {
        signal_hook::flag::register(signal, Arc::clone(&is_stopping))
            .context("could not watch for stop signals")?;
    }
    Ok(is_stopping)
}

/// Creates the runtime directory when missing; the pet, its panels, `show`, and `hide` all share
/// it. It lives only under `XDG_RUNTIME_DIR`, which belongs to the user alone: a shared temporary
/// directory would let another user plant it first.
pub fn runtime_directory() -> anyhow::Result<PathBuf> {
    let root = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .filter(|root| root.is_absolute())
        .context(
            "Clawd keeps his lock and socket in XDG_RUNTIME_DIR, which is unset or relative",
        )?;
    let directory = root.join(RUNTIME_DIRECTORY_NAME);
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&directory)
        .with_context(|| format!("could not create {}", directory.display()))?;
    Ok(directory)
}

pub(super) fn hidden_flag_path(runtime_directory: &Path) -> PathBuf {
    runtime_directory.join(HIDDEN_FLAG_NAME)
}

pub(super) fn lock_path(runtime_directory: &Path) -> PathBuf {
    runtime_directory.join(LOCK_FILE_NAME)
}

fn is_pet_running(lock_path: &Path) -> anyhow::Result<bool> {
    Ok(take_single_instance_lock(lock_path)?.is_none())
}

pub(super) fn take_show_request(runtime_directory: &Path) -> anyhow::Result<bool> {
    match fs::remove_file(runtime_directory.join(SHOW_REQUEST_NAME)) {
        Ok(()) => Ok(true),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error).context("could not read Clawd's show request"),
    }
}

/// Starts a detached pet and waits for its first frame, or for its report that it cannot show one
/// yet. `environment`, when given, replaces this process's own, as a restart passes on the
/// stopped pet's.
pub(super) fn spawn_detached_pet(
    size: FrameSize,
    runtime_directory: &Path,
    environment: Option<&[(OsString, OsString)]>,
) -> anyhow::Result<PetStart> {
    let log_path = runtime_directory.join(LOG_FILE_NAME);
    // The previous pet's log holds why it stopped; this launch's log must start empty for the
    // startup diagnostic.
    match fs::rename(&log_path, runtime_directory.join(PREVIOUS_LOG_FILE_NAME)) {
        Ok(()) => {}
        Err(error) if error.kind() == ErrorKind::NotFound => {}
        Err(error) => return Err(error).context("could not keep Clawd's previous log"),
    }
    let log = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .mode(0o600)
        .custom_flags(OFlags::NOFOLLOW.bits().cast_signed())
        .open(&log_path)
        .context("could not open Clawd's startup log")?;
    let mut command = executable::command();
    if let Some(environment) = environment {
        command.env_clear().envs(environment.iter().cloned());
    }
    let mut child = command
        .arg("pet")
        .arg("--notify-ready")
        .arg("--width")
        .arg(size.width_px.to_string())
        .arg("--height")
        .arg(size.height_px.to_string())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(log)
        .process_group(0)
        .spawn()
        .context("could not start Clawd")?;
    let deadline = Instant::now() + STARTUP_TIMEOUT;
    match wait_for_startup(&mut child, deadline) {
        Ok(StartupReport::Shown) => Ok(PetStart::Shown),
        Ok(StartupReport::WaitingForMonitor) => Ok(PetStart::WaitingForMonitor),
        Ok(StartupReport::NoSession) => {
            stop_once_exited(&mut child, deadline);
            Ok(PetStart::NoSession(with_startup_log(
                anyhow::anyhow!("Clawd found no graphical session to show himself in"),
                &log_path,
            )))
        }
        Err(error) => {
            let _ = child.kill();
            let _ = child.wait();
            Err(with_startup_log(error, &log_path))
        }
    }
}

fn with_startup_log(error: anyhow::Error, log_path: &Path) -> anyhow::Error {
    let mut diagnostic = String::new();
    if let Ok(log) = File::open(log_path) {
        let _ = log
            .take(STARTUP_LOG_BYTES_MAX)
            .read_to_string(&mut diagnostic);
    }
    error.context(format!(
        "Clawd did not start (log: {}): {}",
        log_path.display(),
        diagnostic.trim()
    ))
}

/// Waits until `deadline` for a pet that reported it exits, so its log says why, then kills it
/// if it still runs.
fn stop_once_exited(child: &mut Child, deadline: Instant) {
    while Instant::now() < deadline {
        if !matches!(child.try_wait(), Ok(None)) {
            return;
        }
        thread::sleep(EXIT_POLL_INTERVAL);
    }
    let _ = child.kill();
    let _ = child.wait();
}

/// Tells the launching `show` that Clawd started, once his first frame reached the X server. A
/// pet hidden before its first frame still started, so `show` waits for nothing more.
pub(super) fn report_started(desk_window: &DeskWindow, is_hidden: bool) -> anyhow::Result<()> {
    if !is_hidden {
        desk_window.sync()?;
    }
    report_startup(StartupReport::Shown);
    Ok(())
}

/// Tells the launching `show` how Clawd's startup went. A `show` that stopped waiting, as one
/// interrupted does, is no reason for Clawd to stop.
pub(super) fn report_startup(report: StartupReport) {
    let mut stdout = std::io::stdout().lock();
    if let Err(error) = stdout
        .write_all(&[report.byte()])
        .and_then(|()| stdout.flush())
    {
        eprintln!("could not report Clawd's startup: {error}");
    }
}

fn wait_for_startup(child: &mut Child, deadline: Instant) -> anyhow::Result<StartupReport> {
    let mut stdout = child
        .stdout
        .take()
        .context("Clawd's startup pipe is missing")?;
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        anyhow::ensure!(
            !remaining.is_zero(),
            "timed out waiting for Clawd's first frame"
        );
        let mut descriptors = [PollFd::new(&stdout, PollFlags::IN)];
        match poll(&mut descriptors, Some(&Timespec::try_from(remaining)?)) {
            Ok(0) => anyhow::bail!("timed out waiting for Clawd's first frame"),
            Ok(_) => {
                let mut report = [0];
                stdout
                    .read_exact(&mut report)
                    .context("Clawd exited before displaying its first frame")?;
                return StartupReport::from_byte(report[0])
                    .context("invalid Clawd startup response");
            }
            Err(Errno::INTR) => {}
            Err(error) => return Err(error).context("could not wait for Clawd startup"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn show_and_hide_each_withdraw_the_others_request() -> anyhow::Result<()> {
        let runtime_directory = tempfile::tempdir()?;
        let hidden_flag = hidden_flag_path(runtime_directory.path());
        let show_request = runtime_directory.path().join(SHOW_REQUEST_NAME);

        request_show(runtime_directory.path())?;
        hide_in(runtime_directory.path())?;
        assert!(hidden_flag.exists() && !show_request.exists());

        request_show(runtime_directory.path())?;
        assert!(!hidden_flag.exists() && show_request.exists());
        assert!(take_show_request(runtime_directory.path())?);
        assert!(!take_show_request(runtime_directory.path())?);
        Ok(())
    }

    #[test]
    fn a_held_lock_means_a_pet_is_running() -> anyhow::Result<()> {
        let runtime_directory = tempfile::tempdir()?;
        let lock_path = lock_path(runtime_directory.path());
        assert!(!is_pet_running(&lock_path)?);
        let held_lock = take_single_instance_lock(&lock_path)?;
        assert!(held_lock.is_some());
        assert!(is_pet_running(&lock_path)?);
        drop(held_lock);
        assert!(!is_pet_running(&lock_path)?);
        Ok(())
    }
}
