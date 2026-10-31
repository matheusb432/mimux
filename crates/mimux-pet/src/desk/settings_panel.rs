//! Opens the settings window beside the window that asked for it. One settings window runs at a
//! time.

use std::path::PathBuf;

use super::{
    panel_process::{self, PanelProcess},
    place::ScreenRect,
};
use crate::settings;

/// The settings window this pet started, while it runs.
pub(super) struct SettingsPanel {
    log_path: PathBuf,
    panel: Option<PanelProcess>,
}

impl SettingsPanel {
    pub(super) fn new(log_path: PathBuf) -> Self {
        Self {
            log_path,
            panel: None,
        }
    }

    /// Opens the settings window beside `near`, inside `monitor`, unless it is already open.
    /// Failures are logged.
    pub(super) fn open(&mut self, near: ScreenRect, monitor: ScreenRect) {
        self.reap();
        if self.panel.is_some() {
            return;
        }
        let command = settings::settings_command(Some(panel_process::placement(near, monitor)));
        match PanelProcess::spawn("settings window", command, &self.log_path) {
            Ok(panel) => {
                eprintln!("opened the settings window (process {})", panel.id());
                self.panel = Some(panel);
            }
            Err(error) => eprintln!("could not open the settings window: {error:#}"),
        }
    }

    pub(super) fn reap(&mut self) {
        self.panel.take_if(|panel| !panel.is_running());
    }
}
