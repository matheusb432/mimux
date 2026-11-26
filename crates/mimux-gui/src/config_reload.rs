//! Follows the Ghostty configuration's files and loads the configuration again when one changes,
//! or at once when a `reload_config` binding or the desktop's appearance preview asks, so a window
//! applies edits without restarting.
//!
//! GIO monitors every file loading read or looked for, including absent default files, optional
//! includes, theme candidates, and custom shaders; changes within a short interval load once,
//! off the GTK thread, and a change of the window's appearance file loads almost at once. A change
//! that leaves every file as the last applied load read it, such as one a requested reload already
//! loaded, applies nothing. A configuration whose font fails to load keeps the previous one. Each
//! load reuses what earlier loads made: the shader translations of contents it reads unchanged, and
//! the font cell while the font settings stay the same. [`ReloadSchedule`] decides when loads run
//! and which apply; this module drives it.

mod reload_schedule;

use std::{
    cell::RefCell,
    path::{Path, PathBuf},
    rc::{Rc, Weak},
    time::Duration,
};

use gtk4::{gio, glib, prelude::*};

use self::reload_schedule::{ReloadCause, ReloadSchedule};
use crate::{
    application,
    once_timer::OnceTimer,
    terminal_config::{ConfigInputs, ConfigSource, EarlierLoads, TerminalConfigLoad},
};

/// What a window's configuration reloads from: where it loads from, the files its load depended
/// on, which the reload watches, what that load made, which reloads reuse, and what it read, so a
/// change that leaves those files as they were applies nothing.
pub(crate) struct ConfigWatch {
    pub(crate) source: ConfigSource,
    files: Vec<PathBuf>,
    earlier: EarlierLoads,
    applied: ConfigInputs,
}

impl ConfigWatch {
    /// Follows `load`, from `source`, which the window applied.
    pub(crate) fn after_load(source: ConfigSource, load: &TerminalConfigLoad) -> Self {
        Self {
            source,
            files: load.watched_files(),
            earlier: load.earlier(),
            applied: load.inputs(),
        }
    }
}

/// Editors write a file in several steps; changes this close together load once.
const CHANGE_SETTLE_INTERVAL: Duration = Duration::from_millis(200);
/// The appearance editor replaces the window's appearance file in one step, so its changes load
/// almost at once, which a preview needs.
const APPEARANCE_SETTLE_INTERVAL: Duration = Duration::from_millis(10);

pub(crate) struct ConfigReload {
    source: ConfigSource,
    apply: Box<dyn Fn(TerminalConfigLoad)>,
    monitors: RefCell<Vec<gio::FileMonitor>>,
    settle_timer: OnceTimer,
    schedule: RefCell<ReloadSchedule<ConfigInputs>>,
    /// What earlier loads made, which the next load reuses.
    earlier: EarlierLoads,
}

impl ConfigReload {
    /// Watches the files the configuration depends on and hands each reloaded configuration to
    /// `apply` on the GTK main thread.
    pub(crate) fn new(
        ConfigWatch {
            source,
            files,
            earlier,
            applied,
        }: ConfigWatch,
        apply: impl Fn(TerminalConfigLoad) + 'static,
    ) -> Rc<Self> {
        let reload = Rc::new(Self {
            source,
            apply: Box::new(apply),
            monitors: RefCell::new(Vec::new()),
            settle_timer: OnceTimer::default(),
            schedule: RefCell::new(ReloadSchedule::after_load(applied)),
            earlier,
        });
        reload.watch(&files);
        reload
    }

    /// Loads and applies the configuration again now, which covers changes still settling.
    pub(crate) fn reload(self: &Rc<Self>) {
        self.load(ReloadCause::Requested);
    }

    fn load(self: &Rc<Self>, cause: ReloadCause) {
        self.settle_timer.cancel();
        if !self.schedule.borrow_mut().ask(cause) {
            return;
        }
        let source = self.source.clone();
        let scale = application::expected_content_scale();
        let earlier = self.earlier.clone();
        let reload = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let loaded = gio::spawn_blocking(move || source.load_reusing(scale, &earlier)).await;
            let Some(reload) = reload.upgrade() else {
                return;
            };
            let next = reload.schedule.borrow_mut().finish();
            match loaded {
                Ok(Ok(load)) => reload.apply_load(load, cause),
                Ok(Err(error)) => {
                    eprintln!(
                        "ghostty configuration: warning: the reloaded font did not load, so the previous configuration stays: {error}"
                    );
                }
                Err(_) => eprintln!("ghostty configuration: warning: reloading panicked"),
            }
            if let Some(next) = next {
                reload.load(next);
            }
        });
    }

    /// Watches what `load` read and applies it, unless files changed without changing what the
    /// last applied load read.
    fn apply_load(self: &Rc<Self>, load: TerminalConfigLoad, cause: ReloadCause) {
        self.watch(&load.watched_files());
        let applies = self.schedule.borrow_mut().applies(cause, load.inputs());
        if !applies {
            return;
        }
        eprintln!("ghostty configuration: reloaded");
        load.log();
        (self.apply)(load);
    }

    /// Replaces the monitors with ones on `files`.
    fn watch(self: &Rc<Self>, files: &[PathBuf]) {
        let mut monitors = Vec::with_capacity(files.len());
        for file in files {
            match self.monitor(file) {
                Ok(monitor) => monitors.push(monitor),
                Err(error) => eprintln!(
                    "ghostty configuration: warning: changes to `{}` do not reload it: {error}",
                    file.display()
                ),
            }
        }
        for monitor in self.monitors.replace(monitors) {
            monitor.cancel();
        }
    }
}

impl ConfigReload {
    fn monitor(self: &Rc<Self>, file: &Path) -> Result<gio::FileMonitor, glib::Error> {
        let monitor = gio::File::for_path(file)
            .monitor_file(gio::FileMonitorFlags::WATCH_MOVES, gio::Cancellable::NONE)?;
        let reload = Rc::downgrade(self);
        let settle = if self.source.appearance_file() == Some(file) {
            APPEARANCE_SETTLE_INTERVAL
        } else {
            CHANGE_SETTLE_INTERVAL
        };
        monitor.connect_changed(move |_, _, _, event| {
            if event != gio::FileMonitorEvent::AttributeChanged {
                changed(&reload, settle);
            }
        });
        Ok(monitor)
    }
}

/// Restarts the settle timer, which reloads once the files stop changing for `settle`.
fn changed(reload: &Weak<ConfigReload>, settle: Duration) {
    let Some(reload) = reload.upgrade() else {
        return;
    };
    let weak = Rc::downgrade(&reload);
    reload.settle_timer.start(settle, move || {
        if let Some(reload) = weak.upgrade() {
            reload.load(ReloadCause::FilesChanged);
        }
    });
}

impl Drop for ConfigReload {
    fn drop(&mut self) {
        for monitor in self.monitors.take() {
            monitor.cancel();
        }
    }
}
