use std::{cell::RefCell, num::NonZeroU32, path::PathBuf, rc::Rc};

use anyhow::Context as _;
use gtk4::{gdk, gio, glib, prelude::*};
use mimux_models::{HostSession, connections::ConfiguredServerPort, ghostty::ActivationToken};
use mimux_terminal_renderer::font::ContentScale;

use crate::{
    backend::{Backend, WindowLink},
    desktop_bus,
    instance::QUIT_ACTION,
    launch_log,
    launcher_entry::LauncherEntry,
    server_check,
    session_window::{self, SessionWindow},
    window_role::{ApplicationId, WindowRole},
};

/// Stores the activation token that the next activation presents the window with.
const ACTIVATION_TOKEN_ACTION: &str = "use-activation-token";
/// Selects a profile by name or id; its state is the selected profile's id, empty before the
/// desktop reports one.
const SELECT_PROFILE_ACTION: &str = "select-profile";
/// Shows a session in the session window as the Agents panel's Open does; its parameter is the
/// session's [`HostSession::key`].
const OPEN_SESSION_ACTION: &str = "open-session";
/// Variables through which launchers pass an activation token, in precedence order: Wayland's
/// `xdg-activation`, then X11 startup notification.
const ACTIVATION_TOKEN_VARIABLES: [&str; 2] = ["XDG_ACTIVATION_TOKEN", "DESKTOP_STARTUP_ID"];

pub(crate) struct Launch {
    pub role: WindowRole,
    pub port: ConfiguredServerPort,
    pub profile: Option<String>,
    /// The session the session window shows once it can.
    pub session: Option<HostSession>,
    pub configuration: PathBuf,
    pub executable: PathBuf,
    pub data: PathBuf,
}

struct WindowState {
    role: WindowRole,
    activation_token: RefCell<Option<ActivationToken>>,
    /// The desktop and window shell, until the first activation builds the window around them.
    link: RefCell<Option<WindowLink>>,
    window: RefCell<Option<Rc<SessionWindow>>>,
}

/// Becomes the role's single instance for the port, or forwards the launch to the running one.
/// The running instance raises its window with the launcher's activation token, so the shell
/// lets it take focus.
pub(crate) fn run(launch: Launch) -> anyhow::Result<glib::ExitCode> {
    let id = ApplicationId::new(launch.role, launch.port);
    // X11 window managers read WM_CLASS from the program name; GNOME matches it to the entry.
    glib::set_prgname(Some(id.as_str()));
    glib::set_application_name(launch.role.launcher_name());
    let application = libadwaita::Application::builder()
        .application_id(id.as_str())
        .build();
    let state = Rc::new(WindowState {
        role: launch.role,
        activation_token: RefCell::default(),
        link: RefCell::default(),
        window: RefCell::default(),
    });
    install_actions(&application, &state);
    application.connect_activate(glib::clone!(
        #[strong]
        state,
        move |application| present_window(application, &state)
    ));
    application
        .register(gio::Cancellable::NONE)
        .context("registering the window on the session bus")?;
    if application.is_remote() {
        return raise_existing(&application, &launch);
    }

    server_check::check(launch.port, launch.profile.as_deref())?;
    let entry = launcher_entry(launch.role, &launch)?;
    // The quake extension launches the quake through its entry, so the session window registers
    // it before the quake ever ran.
    let quake_entry = (launch.role == WindowRole::Main)
        .then(|| launcher_entry(WindowRole::Quake, &launch))
        .transpose()?;
    let backend = Backend::new()?;
    let mut desktop = backend.start_desktop(
        launch.role,
        launch.port,
        launch.profile,
        launch.configuration.clone(),
        expected_content_scale(),
    )?;
    for entry in std::iter::once(&entry).chain(&quake_entry) {
        entry.register_if_missing().with_context(|| {
            format!(
                "registering the launcher entry `{}`",
                entry.path().display()
            )
        })?;
    }
    let log_path = launch_log::path(&launch.configuration, launch.port, launch.role);
    let log = launch_log::rotate(&log_path)
        .with_context(|| format!("creating `{}`", log_path.display()))?;
    eprintln!(
        "mimux-gui: the window for port {} logs to `{}`",
        launch.port,
        log_path.display()
    );
    if let Some(session) = &launch.session {
        println!(
            "Opening {session} in a new {} window for port {} once it connects.",
            launch.role.launcher_name(),
            launch.port
        );
    }
    launch_log::redirect_output(&log).context("redirecting output to the log")?;
    eprintln!(
        "started {id} (pid {}) for the server on port {}",
        std::process::id(),
        launch.port
    );
    desktop.log_terminal_config();
    // Only the session window's desktop keeps the appearance choices the settings picker edits.
    let desktop_bus = match launch.role {
        WindowRole::Main => desktop_bus::serve(&application, launch.port, &mut desktop),
        WindowRole::Quake => None,
    };

    state.link.replace(Some(backend.link_window(desktop)));
    if let Some(session) = launch.session {
        state.open_session(session);
    }
    // The terminal background is dark, so the window chrome is too.
    libadwaita::StyleManager::default().set_color_scheme(libadwaita::ColorScheme::ForceDark);
    let exit_code = application.run_with_args(&[id.as_str()]);
    // Dropping the shell closes any terminal a deadline left running before the runtime stops.
    state.link.take();
    state.window.take();
    drop(desktop_bus);
    backend.shut_down();
    if let Err(error) = entry.refresh() {
        eprintln!(
            "refreshing the launcher entry `{}` failed: {error}",
            entry.path().display()
        );
    }
    eprintln!("stopped {id}");
    Ok(exit_code)
}

/// The launcher entry that relaunches `role` for the launch's port and configuration.
fn launcher_entry(role: WindowRole, launch: &Launch) -> anyhow::Result<LauncherEntry> {
    LauncherEntry::new(
        role,
        &ApplicationId::new(role, launch.port),
        launch.port,
        &launch.executable,
        &launch.configuration,
        &launch.data,
    )
}

/// The content scale the window is expected to open at: the first monitor's scale factor under
/// GTK's font resolution. Registering as the primary instance initialized GTK and its display.
pub(crate) fn expected_content_scale() -> ContentScale {
    session_window::gtk_content_scale(expected_scale_factor())
}

/// The first monitor's scale factor, at which windows are expected to open.
pub(crate) fn expected_scale_factor() -> NonZeroU32 {
    gdk::Display::default()
        .and_then(|display| display.monitors().item(0))
        .and_downcast::<gdk::Monitor>()
        .and_then(|monitor| u32::try_from(monitor.scale_factor()).ok())
        .and_then(NonZeroU32::new)
        .unwrap_or(NonZeroU32::MIN)
}

/// Forwards the profile, the session, and the activation token as actions, then the activation
/// itself; the bus delivers them in order, so the running window presents itself with this
/// launch's token.
fn raise_existing(
    application: &libadwaita::Application,
    launch: &Launch,
) -> anyhow::Result<glib::ExitCode> {
    if let Some(profile) = &launch.profile {
        server_check::check(launch.port, Some(profile))?;
        application.activate_action(SELECT_PROFILE_ACTION, Some(&profile.to_variant()));
    }
    if let Some(session) = &launch.session {
        application.activate_action(OPEN_SESSION_ACTION, Some(&session.key().to_variant()));
    }
    let environment = std::fs::read("/proc/self/environ")
        .context("reading the launch environment for an activation token")?;
    if let Some(token) = activation_token_from_environ(&environment) {
        application.activate_action(ACTIVATION_TOKEN_ACTION, Some(&token.as_ref().to_variant()));
    }
    let exit_code = application.run_with_args(&[glib::prgname().unwrap_or_default()]);
    let opening = launch
        .session
        .as_ref()
        .map(|session| format!(" to open {session}"))
        .unwrap_or_default();
    println!(
        "Raised the {} window running for port {}{opening}.",
        launch.role.launcher_name(),
        launch.port
    );
    Ok(exit_code)
}

/// Finds the launcher's activation token in the environment block the process started with. GTK's
/// library constructor removes these variables from the live environment before `main`, keeping
/// them only for its own display, which a forwarding launch never opens.
fn activation_token_from_environ(environment: &[u8]) -> Option<ActivationToken> {
    ACTIVATION_TOKEN_VARIABLES.into_iter().find_map(|name| {
        environment
            .split(|byte| *byte == 0)
            .find_map(|entry| entry.strip_prefix(name.as_bytes())?.strip_prefix(b"="))
            .and_then(|value| String::from_utf8(value.to_vec()).ok())
            .and_then(|token| ActivationToken::try_new(token).ok())
    })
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
    let select_profile = gio::SimpleAction::new_stateful(
        SELECT_PROFILE_ACTION,
        Some(glib::VariantTy::STRING),
        &"".to_variant(),
    );
    // Handling `activate` keeps the state for the desktop to confirm.
    select_profile.connect_activate(glib::clone!(
        #[strong]
        state,
        move |_, parameter| {
            let Some(profile) = parameter.and_then(glib::Variant::str) else {
                return;
            };
            let window = state.window.borrow().clone();
            match window {
                Some(window) => {
                    eprintln!("selecting profile `{profile}`");
                    window.select_profile(profile.to_owned());
                }
                None => eprintln!("ignored selecting profile `{profile}` before the window opened"),
            }
        }
    ));
    let open_session = gio::SimpleAction::new(OPEN_SESSION_ACTION, Some(glib::VariantTy::STRING));
    open_session.connect_activate(glib::clone!(
        #[strong]
        state,
        move |_, parameter| {
            let key = parameter.and_then(glib::Variant::str).unwrap_or_default();
            match HostSession::from_key(key) {
                Some(session) => {
                    eprintln!("opening session `{session}` on request");
                    state.open_session(session);
                }
                None => eprintln!("ignored opening `{key}`, which names no session"),
            }
        }
    ));
    let quit = gio::SimpleAction::new(QUIT_ACTION, None);
    quit.connect_activate(glib::clone!(
        #[weak]
        application,
        #[strong]
        state,
        move |_, _| {
            eprintln!("quitting on request");
            let window = state.window.borrow().clone();
            match window {
                Some(window) => window.close(),
                None => application.quit(),
            }
        }
    ));
    application.add_action(&activation_token);
    application.add_action(&select_profile);
    // `mimux-gui open` targets the session window only.
    if state.role == WindowRole::Main {
        application.add_action(&open_session);
    }
    application.add_action(&quit);
}

impl WindowState {
    /// Shows `session` once the desktop connected, through the window or, before the first
    /// activation built it, its shell.
    fn open_session(&self, session: HostSession) {
        let window = self.window.borrow().clone();
        if let Some(window) = window {
            window.open_session_when_connected(session);
            return;
        }
        match self.link.borrow_mut().as_mut() {
            Some(link) => link.shell.open_session_when_connected(session),
            None => eprintln!("ignored opening `{session}` after the window closed"),
        }
    }
}

fn present_window(application: &libadwaita::Application, state: &WindowState) {
    let existing = state.window.borrow().clone();
    let Some(window) = existing.or_else(|| build_window(application, state)) else {
        eprintln!("ignored an activation after the window closed");
        return;
    };
    let token = state.activation_token.take();
    if token.is_some() {
        eprintln!("raising the window with an activation token");
    } else {
        eprintln!("raising the window without an activation token");
    }
    window.present(token.as_ref());
}

fn build_window(
    application: &libadwaita::Application,
    state: &WindowState,
) -> Option<Rc<SessionWindow>> {
    let profile_action = application
        .lookup_action(SELECT_PROFILE_ACTION)
        .and_downcast::<gio::SimpleAction>()?;
    let link = state.link.take()?;
    let window = SessionWindow::new(application, state.role, link, profile_action);
    state.window.replace(Some(Rc::clone(&window)));
    Some(window)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_wayland_token_wins_and_invalid_or_prefixed_names_are_ignored() {
        let token = |environment: &[u8]| {
            activation_token_from_environ(environment).map(|token| token.as_ref().to_owned())
        };
        assert_eq!(
            token(b"DESKTOP_STARTUP_ID=x11\0XDG_ACTIVATION_TOKEN=wayland\0"),
            Some("wayland".to_owned())
        );
        assert_eq!(
            token(b"XDG_ACTIVATION_TOKEN=\0DESKTOP_STARTUP_ID=x11_TIME5\0"),
            Some("x11_TIME5".to_owned())
        );
        assert_eq!(
            token(b"MY_DESKTOP_STARTUP_ID=no\0DESKTOP_STARTUP_IDX=no\0"),
            None
        );
    }
}
