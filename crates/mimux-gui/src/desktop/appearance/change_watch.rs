//! Tells a desktop task when another process of its port, or its own, may have changed the shared
//! appearance, so it reads the files then instead of on a timer.
//!
//! GIO monitors deliver on the main context current where they were created, and a desktop task
//! has none on its Tokio runtime, so a thread keeps one. Changes close together, such as the
//! several replacements of one transaction, wake the task once.

use std::{
    cell::RefCell,
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
    time::Duration,
};

use anyhow::Context as _;
use gtk4::{
    gio, glib,
    prelude::{FileExt as _, FileMonitorExt as _},
};
use tokio::sync::{Notify, oneshot};

/// A transaction's replacements land within this interval of each other.
const CHANGE_SETTLE_INTERVAL: Duration = Duration::from_millis(100);
/// How often to look anyway when the files could not be monitored.
const UNMONITORED_CHANGE_INTERVAL: Duration = Duration::from_secs(1);

pub(in crate::desktop) struct SharedAppearanceWatch {
    changes: Arc<Notify>,
    context: glib::MainContext,
    main_loop: glib::MainLoop,
}

impl SharedAppearanceWatch {
    /// Returns once `files` are monitored, so a change after this call wakes [`Self::changed`].
    pub(in crate::desktop) async fn start(files: Vec<PathBuf>) -> anyhow::Result<Self> {
        let changes = Arc::new(Notify::new());
        let context = glib::MainContext::new();
        let main_loop = glib::MainLoop::new(Some(&context), false);
        let (ready, monitoring) = oneshot::channel();
        std::thread::Builder::new()
            .name("appearance-watch".to_owned())
            .spawn({
                let changes = Arc::clone(&changes);
                let context = context.clone();
                let main_loop = main_loop.clone();
                move || run_monitors(&files, &context, &main_loop, &changes, ready)
            })
            .context("starting the appearance watch")?;
        monitoring
            .await
            .context("starting the appearance watch failed")?;
        Ok(Self {
            changes,
            context,
            main_loop,
        })
    }

    /// Waits for a change after the last one this returned for.
    pub(in crate::desktop) async fn changed(&self) {
        self.changes.notified().await;
    }
}

impl Drop for SharedAppearanceWatch {
    fn drop(&mut self) {
        let main_loop = self.main_loop.clone();
        self.context.invoke(move || main_loop.quit());
    }
}

/// Monitors `files` until `main_loop` quits, reporting through `ready` once they are monitored.
fn run_monitors(
    files: &[PathBuf],
    context: &glib::MainContext,
    main_loop: &glib::MainLoop,
    changes: &Arc<Notify>,
    ready: oneshot::Sender<()>,
) {
    let run = context.with_thread_default(|| {
        let _monitors = monitor(files, context, changes);
        let _ = ready.send(());
        main_loop.run();
    });
    if let Err(error) = run {
        tracing::warn!(%error, "the shared appearance is not watched");
    }
}

/// Monitors `files` on the current main context; a file that cannot be monitored falls back to
/// waking on [`UNMONITORED_CHANGE_INTERVAL`].
fn monitor(
    files: &[PathBuf],
    context: &glib::MainContext,
    changes: &Arc<Notify>,
) -> Vec<gio::FileMonitor> {
    let settling: Rc<RefCell<Option<glib::Source>>> = Rc::default();
    let mut monitors = Vec::with_capacity(files.len());
    let mut unmonitored = false;
    for file in files {
        match file_monitor(file, &settling, context, changes) {
            Ok(monitor) => monitors.push(monitor),
            Err(error) => {
                tracing::warn!(%error, file = %file.display(), "the shared appearance is not monitored");
                unmonitored = true;
            }
        }
    }
    if unmonitored {
        let changes = Arc::clone(changes);
        glib::timeout_source_new(
            UNMONITORED_CHANGE_INTERVAL,
            None,
            glib::Priority::DEFAULT,
            move || {
                changes.notify_one();
                glib::ControlFlow::Continue
            },
        )
        .attach(Some(context));
    }
    monitors
}

fn file_monitor(
    file: &Path,
    settling: &Rc<RefCell<Option<glib::Source>>>,
    context: &glib::MainContext,
    changes: &Arc<Notify>,
) -> Result<gio::FileMonitor, glib::Error> {
    let monitor = gio::File::for_path(file)
        .monitor_file(gio::FileMonitorFlags::WATCH_MOVES, gio::Cancellable::NONE)?;
    let settling = Rc::clone(settling);
    let context = context.clone();
    let changes = Arc::clone(changes);
    monitor.connect_changed(move |_, _, _, event| {
        if event != gio::FileMonitorEvent::AttributeChanged {
            settle(&settling, &context, &changes);
        }
    });
    Ok(monitor)
}

/// Restarts the settle timer, which wakes the task once the files stop changing.
fn settle(
    settling: &Rc<RefCell<Option<glib::Source>>>,
    context: &glib::MainContext,
    changes: &Arc<Notify>,
) {
    if let Some(timer) = settling.take() {
        timer.destroy();
    }
    let changes = Arc::clone(changes);
    let timer = glib::timeout_source_new(
        CHANGE_SETTLE_INTERVAL,
        None,
        glib::Priority::DEFAULT,
        move || {
            changes.notify_one();
            glib::ControlFlow::Break
        },
    );
    timer.attach(Some(context));
    settling.replace(Some(timer));
}
