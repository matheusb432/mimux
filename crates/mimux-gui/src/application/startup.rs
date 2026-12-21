//! Keeps the requested launch pending while the user starts or sets up the local server.

mod onboarding;

use std::{
    cell::{Cell, RefCell},
    rc::{Rc, Weak},
    time::{Duration, Instant},
};

use gtk4::{gio, glib, prelude::*};
use mimux_gui::{
    server_access::can_retry,
    window_shell::lost_server::{LostServerView, SERVER_STOPPED_TITLE},
};
use mimux_models::{connections::ConfiguredServerPort, ghostty::config::GhosttyConfig};

use crate::{
    lost_server_panel::{
        LeadingAction, LostServerCommand, LostServerHandler, LostServerPanel, StartState,
    },
    once_timer::OnceTimer,
    server_check::{self, Action, Setup},
    server_start,
    style::{self, ChromeColors},
    window_role::WindowRole,
    window_view::WINDOW_TITLE,
};

const RETRY_DELAY: Duration = Duration::from_secs(5);

pub(super) enum LaunchState {
    Ready,
    QuakeOffline(String),
    Cancelled,
}

pub(super) fn check(
    application: &libadwaita::Application,
    launch: &super::Launch,
) -> anyhow::Result<LaunchState> {
    let port = launch.port;
    let role = launch.role;
    let initial = server_check::check(port, launch.profile.as_deref(), Action::Check);
    let pending = match initial {
        Ok(None) => return Ok(LaunchState::Ready),
        Err(error) if !can_retry(&error) => return Err(error),
        Err(error) if role == WindowRole::Quake => {
            eprintln!(
                "mimux-gui: the server on port {port} does not answer, so the quake starts without it and connects once it answers: {error:#}"
            );
            return Ok(LaunchState::QuakeOffline(format!("{error:#}")));
        }
        _ if launch.background => {
            eprintln!(
                "mimux-gui: skipping the background launch. Open {} to finish server setup or reconnect.",
                role.launcher_name()
            );
            return Ok(LaunchState::Cancelled);
        }
        Ok(Some(step)) => Ok(step),
        Err(error) => Err(error),
    };
    let recovery = Recovery::new(application, port, launch.profile.clone());
    let display = gtk4::prelude::WidgetExt::display(&recovery.window);
    let css = style::load(
        &display,
        ChromeColors::from_config(&GhosttyConfig::default()),
    );
    match pending {
        Ok(step) => recovery.setup(step),
        Err(error) => recovery.failed(&error),
    }
    recovery.window.present();
    recovery.wait.run();
    style::unload(&display, &css);
    recovery
        .result
        .take()
        .transpose()
        .map(|result| result.map_or(LaunchState::Cancelled, |()| LaunchState::Ready))
}

struct Recovery {
    window: gtk4::ApplicationWindow,
    panel: Rc<LostServerPanel>,
    onboarding: RefCell<Option<onboarding::Panel>>,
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
            let panel = LostServerPanel::new(LeadingAction::StartServer, handler(weak.clone()));
            let window = gtk4::ApplicationWindow::builder()
                .application(application)
                .title(WINDOW_TITLE)
                .default_width(640)
                .default_height(360)
                .titlebar(&gtk4::HeaderBar::new())
                .child(panel.widget())
                .build();
            Self {
                window,
                panel,
                onboarding: RefCell::default(),
                wait: glib::MainLoop::new(None, false),
                port,
                profile,
                view: RefCell::new(LostServerView {
                    title: SERVER_STOPPED_TITLE,
                    cause: String::new(),
                    retry_at: Some(Instant::now()),
                    explanation: "Start it to open your workspace. This window continues once the server answers.".to_owned(),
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
        if self.onboarding.take().is_some() {
            self.window.set_title(Some(WINDOW_TITLE));
            self.window.set_child(Some(self.panel.widget()));
        }
        let mut view = self.view.borrow_mut();
        view.cause = format!("{error:#}");
        view.retry_at = Some(Instant::now() + RETRY_DELAY);
        self.panel.show(Some(&view));
        let weak = Rc::downgrade(self);
        self.retry.start(RETRY_DELAY, move || {
            if let Some(recovery) = weak.upgrade() {
                recovery.check(Action::Check);
            }
        });
    }

    fn setup(self: &Rc<Self>, step: Setup) {
        self.panel.show(None);
        let weak = Rc::downgrade(self);
        let panel = onboarding::Panel::new(step, move |action| {
            if let Some(recovery) = weak.upgrade() {
                recovery.check(action);
            }
        });
        self.window.set_title(Some("Mimux — Setup"));
        self.window.set_child(Some(&panel.card));
        self.onboarding.replace(Some(panel));
    }

    fn check(self: &Rc<Self>, action: Action) {
        if self.checking.replace(true) {
            return;
        }
        self.retry.cancel();
        if let Some(panel) = self.onboarding.borrow().as_ref() {
            panel.busy(action);
        } else {
            self.view.borrow_mut().retry_at = Some(Instant::now());
            self.panel.show(Some(&self.view.borrow()));
        }
        let (port, profile) = (self.port, self.profile.clone());
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let result =
                gio::spawn_blocking(move || server_check::check(port, profile.as_deref(), action))
                    .await
                    .unwrap_or_else(|_| Err(anyhow::anyhow!("the server check panicked")));
            let Some(recovery) = weak.upgrade() else {
                return;
            };
            recovery.checked(result);
        });
    }

    fn checked(self: &Rc<Self>, result: anyhow::Result<Option<Setup>>) {
        self.checking.set(false);
        match result {
            Err(error) if can_retry(&error) => self.failed(&error),
            Ok(Some(step)) => self.setup(step),
            Err(error) => {
                if let Some(panel) = self.onboarding.borrow().as_ref() {
                    panel.failed(&error);
                } else {
                    self.result.replace(Some(Err(error)));
                    self.window.close();
                }
            }
            Ok(None) => {
                self.result.replace(Some(Ok(())));
                self.window.close();
            }
        }
    }

    fn command(self: &Rc<Self>, command: LostServerCommand) {
        match command {
            LostServerCommand::RetryNow => self.check(Action::Check),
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
                recovery.check(Action::Check);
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
