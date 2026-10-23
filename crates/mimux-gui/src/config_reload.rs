//! Follows the Ghostty configuration's files and loads the configuration again when one changes
//! or a `reload_config` binding asks, so a window applies edits without restarting.
//!
//! GIO monitors every file loading read or looked for, including absent default files, optional
//! includes, theme candidates, and custom shaders; changes within a short interval load once,
//! off the GTK thread. A configuration whose font fails to load keeps the previous one.

use std::{
    cell::{Cell, RefCell},
    path::{Path, PathBuf},
    rc::{Rc, Weak},
    time::Duration,
};

use gtk4::{gio, glib, prelude::*};

use crate::{
    application,
    terminal_config::{ConfigSource, TerminalConfigLoad},
};

/// Editors write a file in several steps; changes this close together load once.
const CHANGE_SETTLE_INTERVAL: Duration = Duration::from_millis(200);

pub(crate) struct ConfigReload {
    source: ConfigSource,
    apply: Box<dyn Fn(TerminalConfigLoad)>,
    monitors: RefCell<Vec<gio::FileMonitor>>,
    settle_timer: RefCell<Option<glib::SourceId>>,
    loading: Cell<bool>,
    /// A reload asked for while one loads, which runs once it finishes.
    reload_pending: Cell<bool>,
}

impl ConfigReload {
    /// Watches `files`, the files the configuration from `source` depends on, and hands each
    /// reloaded configuration to `apply` on the GTK main thread.
    pub(crate) fn new(
        source: ConfigSource,
        files: &[PathBuf],
        apply: impl Fn(TerminalConfigLoad) + 'static,
    ) -> Rc<Self> {
        let reload = Rc::new(Self {
            source,
            apply: Box::new(apply),
            monitors: RefCell::new(Vec::new()),
            settle_timer: RefCell::new(None),
            loading: Cell::new(false),
            reload_pending: Cell::new(false),
        });
        reload.watch(files);
        reload
    }

    /// Loads the configuration again now.
    pub(crate) fn reload(self: &Rc<Self>) {
        if self.loading.replace(true) {
            self.reload_pending.set(true);
            return;
        }
        let source = self.source.clone();
        let scale = application::expected_content_scale();
        let reload = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let loaded = gio::spawn_blocking(move || source.load(scale)).await;
            let Some(reload) = reload.upgrade() else {
                return;
            };
            reload.loading.set(false);
            match loaded {
                Ok(Ok(load)) => {
                    eprintln!("ghostty configuration: reloaded");
                    load.log();
                    reload.watch(&load.watched_files());
                    (reload.apply)(load);
                }
                Ok(Err(error)) => eprintln!(
                    "ghostty configuration: warning: the reloaded font did not load, so the previous configuration stays: {error}"
                ),
                Err(_) => eprintln!("ghostty configuration: warning: reloading panicked"),
            }
            if reload.reload_pending.take() {
                reload.reload();
            }
        });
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
        monitor.connect_changed(move |_, _, _, event| {
            if event != gio::FileMonitorEvent::AttributeChanged {
                changed(&reload);
            }
        });
        Ok(monitor)
    }
}

/// Restarts the settle timer, which reloads once the files stop changing.
fn changed(reload: &Weak<ConfigReload>) {
    let Some(reload) = reload.upgrade() else {
        return;
    };
    if let Some(timer) = reload.settle_timer.take() {
        timer.remove();
    }
    let weak = Rc::downgrade(&reload);
    let timer = glib::timeout_add_local_once(CHANGE_SETTLE_INTERVAL, move || {
        if let Some(reload) = weak.upgrade() {
            reload.settle_timer.take();
            reload.reload();
        }
    });
    reload.settle_timer.replace(Some(timer));
}

impl Drop for ConfigReload {
    fn drop(&mut self) {
        if let Some(timer) = self.settle_timer.take() {
            timer.remove();
        }
        for monitor in self.monitors.take() {
            monitor.cancel();
        }
    }
}
