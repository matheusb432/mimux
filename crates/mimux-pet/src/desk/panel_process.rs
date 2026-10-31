//! The panels the pet starts as processes of this executable, beside the window that asked for
//! them and writing to the desk log. A panel is reaped once it exits and killed once the pet lets
//! go of it, so the pet only ever ends processes it started.

use std::{
    fs::{File, OpenOptions},
    os::unix::fs::OpenOptionsExt,
    path::Path,
    process::{Child, Command},
};

use anyhow::Context;
use rustix::fs::OFlags;

use super::place::ScreenRect;
use crate::panel_window::place::Placement;

/// A panel opens beside `near`, inside `monitor`.
pub(super) fn placement(near: ScreenRect, monitor: ScreenRect) -> Placement {
    Placement {
        near: near.into(),
        monitor: monitor.into(),
    }
}

/// The desk log at `log_path`, opened for appending as a child's output and its errors.
pub(super) fn open_log(log_path: &Path) -> anyhow::Result<(File, File)> {
    let log = OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .custom_flags(OFlags::NOFOLLOW.bits().cast_signed())
        .open(log_path)
        .with_context(|| format!("could not open {}", log_path.display()))?;
    let error_log = log.try_clone().context("could not share the desk log")?;
    Ok((log, error_log))
}

/// One panel process this pet started.
pub(super) struct PanelProcess {
    /// What the panel is called in the log.
    name: &'static str,
    child: Child,
}

impl PanelProcess {
    /// Starts `command`, a panel command of this executable, writing to the desk log.
    pub(super) fn spawn(
        name: &'static str,
        mut command: Command,
        log_path: &Path,
    ) -> anyhow::Result<Self> {
        let (log, error_log) = open_log(log_path)?;
        let child = command
            .stdout(log)
            .stderr(error_log)
            .spawn()
            .with_context(|| format!("could not start the {name}"))?;
        Ok(Self { name, child })
    }

    pub(super) fn id(&self) -> u32 {
        self.child.id()
    }

    /// Whether the panel still runs, reaping it once it has exited. A panel that cannot be checked
    /// counts as ended, so whoever holds it drops it, which kills it.
    pub(super) fn is_running(&mut self) -> bool {
        match self.child.try_wait() {
            Ok(None) => true,
            Ok(Some(_)) => false,
            Err(error) => {
                eprintln!(
                    "could not check the {} (process {}): {error}",
                    self.name,
                    self.child.id()
                );
                false
            }
        }
    }
}

impl Drop for PanelProcess {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[cfg(test)]
mod tests {
    use std::{
        path::PathBuf,
        thread,
        time::{Duration, Instant},
    };

    use super::*;

    fn test_panel(program: &str, arguments: &[&str]) -> PanelProcess {
        PanelProcess {
            name: "test panel",
            child: Command::new(program).args(arguments).spawn().unwrap(),
        }
    }

    #[test]
    fn a_panel_that_exits_stops_running() {
        let mut panel = test_panel("true", &[]);
        let deadline = Instant::now() + Duration::from_secs(10);

        while panel.is_running() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(10));
        }

        assert!(!panel.is_running());
    }

    #[test]
    fn a_dropped_panel_is_killed_and_reaped() {
        let mut panel = test_panel("sleep", &["60"]);
        let process_path = PathBuf::from(format!("/proc/{}", panel.id()));
        assert!(panel.is_running());

        drop(panel);

        assert!(!process_path.exists());
    }
}
