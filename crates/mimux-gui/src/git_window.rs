//! The git window: the git module's projects dashboard and the diff tabs `gtl diff` opens, as its
//! own single-instance application per port. It holds no terminals and keeps no state of its own:
//! the git module keeps its tabs, and the window follows them.

mod commit_search;
mod commits_sidebar;
mod controller;
mod diff_canvas;
mod diff_page;
mod edit_project;
mod files_sidebar;
mod projects_page;
mod push;
mod push_claims;
mod rename_tab;
mod scene;
mod segmented;
mod view;

use std::{
    cell::RefCell,
    io::IsTerminal as _,
    path::PathBuf,
    process::ExitCode,
    rc::{Rc, Weak},
};

use anyhow::Context as _;
use gtk4::{gio, glib, prelude::*};
use mimux_models::{connections::ConfiguredServerPort, ghostty::ActivationToken};

use crate::{
    application::{ACTIVATION_TOKEN_ACTION, activation_token_from_environ},
    instance::QUIT_ACTION,
    launch_log,
    launcher_entry::LauncherEntry,
    window_role::{ApplicationId, WindowKind},
};

const KIND: WindowKind = WindowKind::Git;
const WORKER_THREADS: usize = 2;

pub(crate) struct GitLaunch {
    pub port: ConfiguredServerPort,
    /// Leaves a running window as it is and starts a new one minimized.
    pub background: bool,
    pub configuration: PathBuf,
    pub executable: PathBuf,
    pub data: PathBuf,
}

struct WindowState {
    port: ConfiguredServerPort,
    runtime: tokio::runtime::Handle,
    minimized_start: std::cell::Cell<bool>,
    activation_token: RefCell<Option<ActivationToken>>,
    window: RefCell<Option<Rc<view::GitWindow>>>,
}

pub(crate) use scene::run_scene;

/// Runs `action` on the target while it lives, for signal handlers that must not keep it alive.
fn on<T: 'static>(weak: Weak<T>, action: impl Fn(&Rc<T>) + 'static) -> impl Fn() + 'static {
    move || {
        if let Some(target) = weak.upgrade() {
            action(&target);
        }
    }
}

/// Becomes the port's git window, or forwards the launch to the running one, which raises itself
/// unless the launch is a background one.
pub(crate) fn run(launch: &GitLaunch) -> anyhow::Result<ExitCode> {
    let id = ApplicationId::new(KIND, launch.port);
    glib::set_prgname(Some(id.as_str()));
    glib::set_application_name(KIND.launcher_name());
    let application = libadwaita::Application::builder()
        .application_id(id.as_str())
        .build();
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(WORKER_THREADS)
        .thread_name("mimux-gui-git")
        .enable_all()
        .build()
        .context("starting the background runtime")?;
    let state = Rc::new(WindowState {
        port: launch.port,
        runtime: runtime.handle().clone(),
        minimized_start: std::cell::Cell::new(launch.background),
        activation_token: RefCell::default(),
        window: RefCell::default(),
    });
    install_actions(&application, &state);
    application.connect_activate(glib::clone!(
        #[strong]
        state,
        move |application| present(application, &state)
    ));
    application
        .register(gio::Cancellable::NONE)
        .context("registering the window on the session bus")?;
    if application.is_remote() {
        return raise_existing(&application, launch);
    }
    let interactive = std::io::stderr().is_terminal();
    run_primary(&application, &state, launch, &id).inspect_err(|error| {
        if !interactive {
            notify_launch_failure(&application, error);
        }
    })
}

fn run_primary(
    application: &libadwaita::Application,
    state: &Rc<WindowState>,
    launch: &GitLaunch,
    id: &ApplicationId,
) -> anyhow::Result<ExitCode> {
    libadwaita::StyleManager::default().set_color_scheme(libadwaita::ColorScheme::ForceDark);
    let entry = LauncherEntry::new(
        KIND,
        id,
        launch.port,
        &launch.executable,
        &launch.configuration,
        &launch.data,
    )?;
    entry.register_if_missing().with_context(|| {
        format!(
            "registering the launcher entry `{}`",
            entry.path().display()
        )
    })?;
    let log_path = launch_log::path(&launch.configuration, launch.port, KIND);
    let log = launch_log::rotate(&log_path)
        .with_context(|| format!("creating `{}`", log_path.display()))?;
    eprintln!(
        "mimux-gui: the git window for port {} logs to `{}`",
        launch.port,
        log_path.display()
    );
    launch_log::redirect_output(&log).context("redirecting output to the log")?;
    launch_log::trace_warnings();
    eprintln!(
        "started {id} (pid {}) for the server on port {}",
        std::process::id(),
        launch.port
    );
    let exit_code = application.run_with_args(&[id.as_str()]);
    if let Some(window) = state.window.take() {
        window.shut_down();
    }
    if let Err(error) = entry.refresh() {
        eprintln!(
            "refreshing the launcher entry `{}` failed: {error}",
            entry.path().display()
        );
    }
    eprintln!("stopped {id}");
    Ok(if exit_code == glib::ExitCode::SUCCESS {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}

fn raise_existing(
    application: &libadwaita::Application,
    launch: &GitLaunch,
) -> anyhow::Result<ExitCode> {
    if launch.background {
        println!(
            "The {} window for port {} is already running.",
            KIND.launcher_name(),
            launch.port
        );
        return Ok(ExitCode::SUCCESS);
    }
    let environment = std::fs::read("/proc/self/environ")
        .context("reading the launch environment for an activation token")?;
    if let Some(token) = activation_token_from_environ(&environment) {
        application.activate_action(ACTIVATION_TOKEN_ACTION, Some(&token.as_ref().to_variant()));
    }
    application.run_with_args(&[glib::prgname().unwrap_or_default()]);
    println!(
        "Raised the {} window running for port {}.",
        KIND.launcher_name(),
        launch.port
    );
    Ok(ExitCode::SUCCESS)
}

fn install_actions(application: &libadwaita::Application, state: &Rc<WindowState>) {
    let activation_token =
        gio::SimpleAction::new(ACTIVATION_TOKEN_ACTION, Some(glib::VariantTy::STRING));
    activation_token.connect_activate(glib::clone!(
        #[strong]
        state,
        move |_, parameter| {
            *state.activation_token.borrow_mut() = parameter
                .and_then(glib::Variant::str)
                .and_then(|token| ActivationToken::try_new(token.to_owned()).ok());
        }
    ));
    let quit = gio::SimpleAction::new(QUIT_ACTION, None);
    quit.connect_activate(glib::clone!(
        #[weak]
        application,
        move |_, _| application.quit()
    ));
    application.add_action(&activation_token);
    application.add_action(&quit);
}

/// Builds the window on the first activation and raises it on the others.
fn present(application: &libadwaita::Application, state: &WindowState) {
    let window = state
        .window
        .borrow_mut()
        .get_or_insert_with(|| view::GitWindow::new(application, state.port, state.runtime.clone()))
        .clone();
    if state.minimized_start.take() {
        eprintln!("starting the window minimized in the background");
        window.window().minimize();
        window.window().present();
        return;
    }
    if let Some(token) = state.activation_token.take() {
        window.window().set_startup_id(token.as_ref());
    }
    window.window().present();
}

fn notify_launch_failure(application: &libadwaita::Application, error: &anyhow::Error) {
    let notification = gio::Notification::new(&format!("{} could not start", KIND.launcher_name()));
    notification.set_body(Some(&format!("{error:#}")));
    notification.set_priority(gio::NotificationPriority::High);
    application.send_notification(Some("launch-failed"), &notification);
    if let Some(connection) = application.dbus_connection()
        && let Err(flush) = connection.flush_sync(gio::Cancellable::NONE)
    {
        eprintln!("sending the launch failure notification failed: {flush}");
    }
}
