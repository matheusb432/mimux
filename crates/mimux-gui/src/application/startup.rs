//! Keeps the GUI available to recover a server that is down when the window starts.

use std::{
    cell::{Cell, RefCell},
    rc::{Rc, Weak},
    time::{Duration, Instant},
};

use gtk4::{gio, glib, prelude::*};
use mimux_gui::{
    server_access::can_retry,
    window_shell::lost_server::{LOST_SERVER_TITLE, LostServerView},
};
use mimux_models::{connections::ConfiguredServerPort, ghostty::config::GhosttyConfig};

use crate::{
    lost_server_panel::{LostServerCommand, LostServerHandler, LostServerPanel, StartState},
    once_timer::OnceTimer,
    server_check, server_start,
    style::{self, ChromeColors},
};

const RETRY_DELAY: Duration = Duration::from_secs(5);

/// Checks startup requirements, offering recovery for an unavailable server. A closed recovery
/// window returns `false`; configuration and authentication failures keep their launch errors.
pub(super) fn check(
    application: &libadwaita::Application,
    port: ConfiguredServerPort,
    profile: Option<&str>,
) -> anyhow::Result<bool> {
    let error = match server_check::check(port, profile) {
        Ok(()) => return Ok(true),
        Err(error) if can_retry(&error) => error,
        Err(error) => return Err(error),
    };
    let recovery = Recovery::new(application, port, profile.map(str::to_owned));
    let display = gtk4::prelude::WidgetExt::display(&recovery.window);
    let css = style::load(
        &display,
        ChromeColors::from_config(&GhosttyConfig::default()),
    );
    recovery.failed(&error);
    recovery.window.present();
    recovery.wait.run();
    style::unload(&display, &css);
    recovery
        .result
        .take()
        .transpose()
        .map(|result| result.is_some())
}

struct Recovery {
    window: gtk4::ApplicationWindow,
    panel: Rc<LostServerPanel>,
    wait: glib::MainLoop,
    port: ConfiguredServerPort,
    profile: Option<String>,
    view: RefCell<LostServerView>,
    checking: Cell<bool>,
    retry: OnceTimer,
    result: RefCell<Option<anyhow::Result<()>>>,
}

impl Recovery {
    fn new(
        application: &libadwaita::Application,
        port: ConfiguredServerPort,
        profile: Option<String>,
    ) -> Rc<Self> {
        let recovery: Rc<Self> = Rc::new_cyclic(|weak: &std::rc::Weak<Self>| {
            let panel = LostServerPanel::new(handler(weak.clone()));
            let window = gtk4::ApplicationWindow::builder()
                .application(application)
                .title("Mimux — Server unreachable")
                .default_width(640)
                .default_height(360)
                .titlebar(&gtk4::HeaderBar::new())
                .child(panel.widget())
                .build();
            Self {
                window,
                panel,
                wait: glib::MainLoop::new(None, false),
                port,
                profile,
                view: RefCell::new(LostServerView {
                    title: LOST_SERVER_TITLE,
                    cause: String::new(),
                    retry_at: Some(Instant::now()),
                    explanation: "This window opens your workspace as soon as the server answers. Your sessions keep running.".to_owned(),
                    local_shell: false,
                }),
                checking: Cell::new(false),
                retry: OnceTimer::default(),
                result: RefCell::default(),
            }
        });
        recovery.window.connect_close_request(glib::clone!(
            #[weak]
            recovery,
            #[upgrade_or]
            glib::Propagation::Proceed,
            move |_| {
                recovery.wait.quit();
                glib::Propagation::Proceed
            }
        ));
        recovery
    }

    fn failed(self: &Rc<Self>, error: &anyhow::Error) {
        let mut view = self.view.borrow_mut();
        view.cause = format!("{error:#}");
        view.retry_at = Some(Instant::now() + RETRY_DELAY);
        self.panel.show(Some(&view));
        let weak = Rc::downgrade(self);
        self.retry.start(RETRY_DELAY, move || {
            if let Some(recovery) = weak.upgrade() {
                recovery.check();
            }
        });
    }

    fn check(self: &Rc<Self>) {
        if self.checking.replace(true) {
            return;
        }
        self.retry.cancel();
        self.view.borrow_mut().retry_at = Some(Instant::now());
        self.panel.show(Some(&self.view.borrow()));
        let (port, profile) = (self.port, self.profile.clone());
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let result = gio::spawn_blocking(move || server_check::check(port, profile.as_deref()))
                .await
                .unwrap_or_else(|_| Err(anyhow::anyhow!("the server check panicked")));
            let Some(recovery) = weak.upgrade() else {
                return;
            };
            recovery.checking.set(false);
            match result {
                Err(error) if can_retry(&error) => recovery.failed(&error),
                result => {
                    recovery.result.replace(Some(result));
                    recovery.window.close();
                }
            }
        });
    }

    fn command(self: &Rc<Self>, command: LostServerCommand) {
        match command {
            LostServerCommand::RetryNow => self.check(),
            LostServerCommand::StartServer => self.start_server(),
            // The recovery window offers no local shell.
            LostServerCommand::OpenLocalShell => {}
        }
    }

    fn start_server(self: &Rc<Self>) {
        self.panel.show_start(&StartState::Starting);
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let result = gio::spawn_blocking(server_start::start_service)
                .await
                .unwrap_or_else(|_| {
                    server_start::ServerStart::Failed(
                        "the service manager request panicked".to_owned(),
                    )
                });
            let Some(recovery) = weak.upgrade() else {
                return;
            };
            recovery
                .panel
                .show_start(&StartState::Ended(result.notice()));
            if result.retries() {
                recovery.check();
            }
        });
    }
}

fn handler(recovery: Weak<Recovery>) -> LostServerHandler {
    Rc::new(move |command| {
        if let Some(recovery) = recovery.upgrade() {
            recovery.command(command);
        }
    })
}
