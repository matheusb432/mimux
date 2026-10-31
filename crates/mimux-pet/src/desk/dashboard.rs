//! Opens the sessions dashboard beside the window that asked for it. One dashboard runs at a
//! time.

use std::path::PathBuf;

use super::{
    panel_process::{self, PanelProcess},
    place::ScreenRect,
};
use crate::{report::SessionId, sessions};

/// The dashboard process this pet started, while it runs.
pub(super) struct DashboardPanel {
    log_path: PathBuf,
    panel: Option<PanelProcess>,
}

impl DashboardPanel {
    pub(super) fn new(log_path: PathBuf) -> Self {
        Self {
            log_path,
            panel: None,
        }
    }

    /// Opens the dashboard beside `near`, inside `monitor`, marking the done sessions, unless it
    /// is already open, and reports whether it opened. Failures are logged.
    pub(super) fn open(
        &mut self,
        near: ScreenRect,
        monitor: ScreenRect,
        done_session_ids: &[SessionId],
    ) -> bool {
        self.reap();
        if self.panel.is_some() {
            return false;
        }
        let command =
            sessions::sessions_command(panel_process::placement(near, monitor), done_session_ids);
        let spawned = PanelProcess::spawn("sessions dashboard", command, &self.log_path);
        match spawned {
            Ok(panel) => {
                eprintln!("opened the sessions dashboard (process {})", panel.id());
                self.panel = Some(panel);
                true
            }
            Err(error) => {
                eprintln!("could not open the sessions dashboard: {error:#}");
                false
            }
        }
    }

    pub(super) fn reap(&mut self) {
        self.panel.take_if(|panel| !panel.is_running());
    }
}
