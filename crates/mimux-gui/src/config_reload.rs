//! Follows the Ghostty configuration's files and loads the configuration again when one changes,
//! or at once when a `reload_config` binding or the desktop's appearance preview asks, so a window
//! applies edits without restarting.
//!
//! GIO monitors every file loading read or looked for, including absent default files, optional
//! includes, theme candidates, and custom shaders; changes within a short interval load once,
//! off the GTK thread. A change that leaves every file as the last applied load read it, such as
//! one a requested reload already loaded, applies nothing. A configuration whose font fails to
//! load keeps the previous one. Each load takes the previous load's shader translations for the
//! files whose contents it reads unchanged, as an appearance preview that changes no shader does.
//! [`ReloadSchedule`] decides when loads run and which apply; this module drives it.

mod reload_schedule;

use std::{
    cell::RefCell,
    path::{Path, PathBuf},
    rc::{Rc, Weak},
    time::Duration,
};

use gtk4::{gio, glib, prelude::*};
use mimux_gui::custom_shaders::TranslatedShaders;

use self::reload_schedule::{ReloadCause, ReloadSchedule};
use crate::{
    application,
    once_timer::OnceTimer,
    terminal_config::{ConfigInputs, ConfigSource, TerminalConfigLoad},
};

/// Editors write a file in several steps; changes this close together load once.
const CHANGE_SETTLE_INTERVAL: Duration = Duration::from_millis(200);

pub(crate) struct ConfigReload {
    source: ConfigSource,
    apply: Box<dyn Fn(TerminalConfigLoad)>,
    monitors: RefCell<Vec<gio::FileMonitor>>,
    settle_timer: OnceTimer,
    schedule: RefCell<ReloadSchedule<ConfigInputs>>,
    /// The last load's shader translations, which the next load takes.
    translations: RefCell<TranslatedShaders>,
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
            settle_timer: OnceTimer::default(),
            schedule: RefCell::default(),
            translations: RefCell::default(),
        });
        reload.watch(files);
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
        let translations = self.translations.take();
        let reload = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let loaded = gio::spawn_blocking(move || {
                let load = source.load_translated(scale, &translations);
                (load, translations)
            })
            .await;
            let Some(reload) = reload.upgrade() else {
                return;
            };
            let next = reload.schedule.borrow_mut().finish();
            match loaded {
                Ok((Ok(mut load), _)) => {
                    reload.translations.replace(load.take_translations());
                    reload.apply_load(load, cause);
                }
                Ok((Err(error), translations)) => {
                    reload.translations.replace(translations);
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
    let weak = Rc::downgrade(&reload);
    reload.settle_timer.start(CHANGE_SETTLE_INTERVAL, move || {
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
