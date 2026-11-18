mod startup;

use std::{
    cell::{Cell, RefCell},
    io::IsTerminal as _,
    path::{Path, PathBuf},
    rc::Rc,
};

use anyhow::Context as _;
use gtk4::{gdk, gio, glib, prelude::*};
use mimux_client::local_server::quake::placement::read_quake_placement;
use mimux_gui::{
    quake::{
        desk_presence::{DeskPresenceWatch, ServerDeskPresence, report_desk_presence},
        dock::QuakeDock,
        dock_bus::QuakeDockBus,
    },
    server_access::can_retry,
    summon_context::{SummonContext, SummonTab},
};
use mimux_models::{
    HostSession, connections::ConfiguredServerPort, ghostty::ActivationToken,
    quake::placement::QuakePlacement,
};
use mimux_terminal_renderer::font::ContentScale;

use crate::{
    backend::{Backend, DesktopStart, StartedDesktop, WindowLink},
    desktop_bus,
    instance::{QUIT_ACTION, SummonRead},
    launch_log,
    launch_timing::{LaunchStep, LaunchTiming},
    launcher_entry::LauncherEntry,
    server_check,
    session_window::{self, SessionWindow},
    surface_layout::FramebufferScale,
    terminal_config::{ConfigSource, ShaderPrefetch},
    window_role::{ApplicationId, WindowRole},
};

/// Stores the activation token that the next activation presents the window with.
pub(crate) const ACTIVATION_TOKEN_ACTION: &str = "use-activation-token";
/// Selects a profile by name or id; its state is the selected profile's id, empty before the
/// desktop reports one.
const SELECT_PROFILE_ACTION: &str = "select-profile";
/// Publishes whether the window is active and what its shown tab shows, for `mimux-gui ask
/// toggle` to read; its state is a [`SummonContext`] that only the window changes.
pub(crate) const CONTEXT_ACTION: &str = "context";
const OPEN_SETTINGS_ACTION: &str = "open-settings";
/// Hides the Ask window while it is active, and otherwise shows the conversation its parameter,
/// the [`SummonContext`] of the window in focus, calls for, once the activation that follows
/// presents it.
const ASK_TOGGLE_ACTION: &str = "toggle";
/// Writes its parameter, why a forwarded `mimux-gui ask toggle` skipped a window, to the Ask
/// window's log.
const SUMMON_WARNING_ACTION: &str = "summon-warning";
/// Shows a session in the window as the Agents panel's Open does, or in the quake window as it
/// opens its own sessions; its parameter is the session's [`HostSession::key`].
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
    pub settings: bool,
    /// What the window in focus showed when `mimux-gui ask toggle` ran, which the Ask window
    /// toggles with, and the windows whose context it did not read, which the Ask window logs.
    pub summon: Option<SummonRead>,
    /// The window starts in the background: the quake for its GNOME Shell extension, which keeps
    /// it hidden, and the Ask window minimized. A running window stays as it is, and a server
    /// that does not answer ends an Ask window's launch without the recovery window.
    pub background: bool,
    pub configuration: PathBuf,
    pub executable: PathBuf,
    pub data: PathBuf,
}

enum LaunchTarget {
    Session(HostSession),
    Settings,
}

/// A summon of the Ask window, waiting for the activation that presents or hides it.
struct AskToggle {
    /// The tab the user viewed, whose project's conversation the Ask window shows.
    tab: Option<SummonTab>,
}

struct WindowState {
    role: WindowRole,
    pending_target: RefCell<Option<LaunchTarget>>,
    /// The Ask window's next toggle; a new Ask window first shows the conversation its launch
    /// calls for.
    ask_toggle: RefCell<Option<AskToggle>>,
    /// Whether the first activation maps the window minimized, for an Ask window started in the
    /// background.
    minimized_start: Cell<bool>,
    activation_token: RefCell<Option<ActivationToken>>,
    /// The desktop and window shell, until the first activation builds the window around them.
    link: RefCell<Option<WindowLink>>,
    /// The launch's timing, until the first activation hands it to the window it builds.
    launch_timing: RefCell<Option<LaunchTiming>>,
    /// The quake's dock, which the quake window serves once the first activation builds it.
    quake_bus: RefCell<Option<Rc<QuakeDockBus>>>,
    window: RefCell<Option<Rc<SessionWindow>>>,
}

/// Becomes the role's single instance for the port, or forwards the launch to the running one.
/// The running instance raises its window with the launcher's activation token, so the shell
/// lets it take focus. The primary instance records its launch's steps in `timing`.
pub(crate) fn run(launch: Launch, mut timing: LaunchTiming) -> anyhow::Result<glib::ExitCode> {
    let id = ApplicationId::new(launch.role, launch.port);
    // Under Wayland GTK names the application's windows by its id; the program name names them
    // under X11, as WM_CLASS, and names windows outside the application. GNOME matches either to
    // the launcher entry.
    glib::set_prgname(Some(id.as_str()));
    glib::set_application_name(launch.role.launcher_name());
    let application = libadwaita::Application::builder()
        .application_id(id.as_str())
        .build();
    let state = Rc::new(WindowState {
        role: launch.role,
        pending_target: RefCell::new(
            launch
                .session
                .clone()
                .map(LaunchTarget::Session)
                .or_else(|| launch.settings.then_some(LaunchTarget::Settings)),
        ),
        // A background start shows no conversation until the first toggle.
        ask_toggle: RefCell::new((launch.role == WindowRole::Ask && !launch.background).then(
            || {
                AskToggle {
                    tab: launch
                        .summon
                        .as_ref()
                        .and_then(|read| read.context.tab.clone()),
                }
            },
        )),
        minimized_start: Cell::new(launch.role == WindowRole::Ask && launch.background),
        activation_token: RefCell::default(),
        link: RefCell::default(),
        launch_timing: RefCell::default(),
        quake_bus: RefCell::default(),
        window: RefCell::default(),
    });
    install_actions(&application, &state);
    // Translating the configured shaders takes about as long as GTK takes to start, which
    // registering a primary instance does; a launch that forwards drops the translations.
    let shaders = ConfigSource::user(
        &launch.configuration,
        launch.port,
        launch.role.desktop_window(),
    )
    .prefetch_shaders();
    application.connect_activate(glib::clone!(
        #[strong]
        state,
        move |application| present_window(application, &state)
    ));
    application
        .register(gio::Cancellable::NONE)
        .context("registering the window on the session bus")?;
    if application.is_remote() {
        if launch.background {
            println!(
                "The {} window for port {} is already running.",
                launch.role.launcher_name(),
                launch.port
            );
            return Ok(glib::ExitCode::SUCCESS);
        }
        return raise_existing(&application, &launch);
    }
    timing.finish(LaunchStep::Toolkit);

    // A launcher shows none of the window's output, so the desktop says why it did not start.
    let interactive = std::io::stderr().is_terminal();
    let role = launch.role;
    run_primary(&application, &state, launch, timing, shaders, &id).inspect_err(|error| {
        if !interactive {
            notify_launch_failure(&application, role, error);
        }
    })
}

/// Runs the role's window as the port's single instance, until it closes.
fn run_primary(
    application: &libadwaita::Application,
    state: &Rc<WindowState>,
    launch: Launch,
    mut timing: LaunchTiming,
    shaders: ShaderPrefetch,
    id: &ApplicationId,
) -> anyhow::Result<glib::ExitCode> {
    libadwaita::StyleManager::default().set_color_scheme(libadwaita::ColorScheme::ForceDark);
    let entry = register_launcher_entries(&launch)?;
    let unreachable = if launch.role == WindowRole::Quake {
        quake_server_unreachable(launch.port)?
    } else if launch.background {
        if let Err(error) = server_check::check(launch.port, None) {
            anyhow::ensure!(can_retry(&error), error);
            eprintln!(
                "mimux-gui: not starting the {} window in the background, since the server on port {} does not answer: {error:#}",
                launch.role.launcher_name(),
                launch.port
            );
            return Ok(glib::ExitCode::SUCCESS);
        }
        None
    } else if !startup::check(application, launch.port, launch.profile.as_deref())? {
        return Ok(glib::ExitCode::SUCCESS);
    } else {
        None
    };
    timing.finish(LaunchStep::ServerChecked);
    let backend = Backend::new()?;
    let start = DesktopStart {
        role: launch.role,
        port: launch.port,
        profile: launch.profile,
        configuration: launch.configuration.clone(),
        scale: expected_content_scale(),
        shaders,
    };
    let mut desktop = match unreachable {
        None => start_window(&backend, start, &mut timing)?,
        Some(cause) => backend.start_quake_awaiting_server(start, cause, &mut timing)?,
    };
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
    launch_log::trace_warnings();
    eprintln!(
        "started {id} (pid {}) for the server on port {}",
        std::process::id(),
        launch.port
    );
    for warning in launch.summon.iter().flat_map(|read| &read.skipped) {
        tracing::warn!("{warning}");
    }
    desktop.log_terminal_config();
    // The window with the Settings tab answers the settings picker it runs, through the desktop
    // that keeps the appearance choices the picker edits.
    let desktop_bus = launch
        .role
        .capabilities()
        .settings_tab
        .then(|| desktop_bus::serve(application, launch.port, &mut desktop))
        .flatten();
    if launch.role == WindowRole::Quake {
        state.quake_bus.replace(
            serve_quake_dock(application, id, &launch.configuration, launch.port).map(Rc::new),
        );
    }
    let _desk_presence = (launch.role == WindowRole::Quake)
        .then(|| follow_desk_presence(application, &backend, launch.port))
        .flatten();

    let link = backend.link_window(desktop);
    timing.follow_shell(&link.shell);
    state.link.replace(Some(link));
    state.launch_timing.replace(Some(timing));
    match state.pending_target.take() {
        Some(LaunchTarget::Session(session)) => state.open_session(session),
        Some(LaunchTarget::Settings) => state.open_settings(),
        None => {}
    }
    let exit_code = application.run_with_args(&[id.as_str()]);
    // Dropping the shell closes any terminal a deadline left running before the runtime stops.
    state.link.take();
    state.window.take();
    state.quake_bus.take();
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

/// Starts the window against the server the launch check reached. A quake whose server stops
/// answering meanwhile, as when it restarts, starts without it and waits for it instead.
fn start_window(
    backend: &Backend,
    start: DesktopStart,
    timing: &mut LaunchTiming,
) -> anyhow::Result<StartedDesktop> {
    if start.role != WindowRole::Quake {
        return backend.start_desktop(start, timing);
    }
    // The first start consumes the shader translations, which the terminal load then makes itself.
    let awaiting = DesktopStart {
        role: start.role,
        port: start.port,
        profile: None,
        configuration: start.configuration.clone(),
        scale: start.scale,
        shaders: ShaderPrefetch::default(),
    };
    match backend.start_desktop(start, timing) {
        Err(error) if can_retry(&error) => {
            eprintln!(
                "mimux-gui: the server on port {} stopped answering while the quake started, so the quake waits for it: {error:#}",
                awaiting.port
            );
            backend.start_quake_awaiting_server(awaiting, format!("{error:#}"), timing)
        }
        started => started,
    }
}

/// Why the quake's server does not answer, which the quake starts without, waiting for it; a
/// server that answers but refuses the window, such as one rejecting the credential, fails the
/// launch.
fn quake_server_unreachable(port: ConfiguredServerPort) -> anyhow::Result<Option<String>> {
    let Err(error) = server_check::check(port, None) else {
        return Ok(None);
    };
    anyhow::ensure!(can_retry(&error), error);
    eprintln!(
        "mimux-gui: the server on port {port} does not answer, so the quake starts without it and connects once it answers: {error:#}"
    );
    Ok(Some(format!("{error:#}")))
}

/// Registers the launch's role's entry, and the session window the quake's too, returning the
/// role's entry, which the window refreshes once it closes.
fn register_launcher_entries(launch: &Launch) -> anyhow::Result<LauncherEntry> {
    let entry = launcher_entry(launch.role, launch)?;
    // The quake extension launches the quake through its entry, so the session window registers
    // it before the quake ever ran.
    let quake_entry = (launch.role == WindowRole::Main)
        .then(|| launcher_entry(WindowRole::Quake, launch))
        .transpose()?;
    // GNOME Shell drops the notifications of an application without an entry, so registering
    // first lets a start that fails below say why. The quake has no window yet and no pinned
    // launcher, so it brings its entry up to date, with the action its extension starts it by.
    for entry in std::iter::once(&entry).chain(&quake_entry) {
        let registered = if launch.role == WindowRole::Quake {
            entry.refresh()
        } else {
            entry.register_if_missing()
        };
        registered.with_context(|| {
            format!(
                "registering the launcher entry `{}`",
                entry.path().display()
            )
        })?;
    }
    Ok(entry)
}

/// Serves the quake's dock with the placement Mimux's configuration sets, falling back to the
/// default placement when the configuration is invalid.
fn serve_quake_dock(
    application: &libadwaita::Application,
    id: &ApplicationId,
    configuration: &Path,
    port: ConfiguredServerPort,
) -> Option<QuakeDockBus> {
    let placement = read_quake_placement(configuration).unwrap_or_else(|error| {
        tracing::warn!(
            error = format!("{error:#}"),
            "docking the quake by default, since its placement is invalid"
        );
        QuakePlacement::default()
    });
    let (dock, failure) = QuakeDock::load(configuration, port, placement);
    if let Some(error) = failure {
        tracing::warn!(
            error = format!("{error:#}"),
            "the quake remembers no resized size"
        );
    }
    let Some(connection) = application.dbus_connection() else {
        tracing::warn!("the quake has no session bus, so the GNOME Shell extension cannot dock it");
        return None;
    };
    QuakeDockBus::serve(&connection, id.as_str(), dock)
        .inspect_err(|error| {
            tracing::warn!(%error, "the quake's dock interface did not register");
        })
        .ok()
}

/// Follows whether the owner sits at the desk and reports it to the quake's server while the
/// returned watch lives; `None` without a session bus.
fn follow_desk_presence(
    application: &libadwaita::Application,
    backend: &Backend,
    port: ConfiguredServerPort,
) -> Option<DeskPresenceWatch> {
    let connection = application.dbus_connection()?;
    let application_id = application.application_id()?.to_string();
    let (presence, followed) = tokio::sync::watch::channel(None);
    let watch = DeskPresenceWatch::start(&connection, application_id, presence);
    backend.spawn(report_desk_presence(
        followed,
        ServerDeskPresence::new(port),
    ));
    Some(watch)
}

/// Shows the error that stopped the window from starting as a desktop notification.
fn notify_launch_failure(
    application: &libadwaita::Application,
    role: WindowRole,
    error: &anyhow::Error,
) {
    let notification = gio::Notification::new(&format!("{} could not start", role.launcher_name()));
    notification.set_body(Some(&format!("{error:#}")));
    notification.set_priority(gio::NotificationPriority::High);
    application.send_notification(Some("launch-failed"), &notification);
    // The process exits next, so the notification leaves before it does.
    if let Some(connection) = application.dbus_connection()
        && let Err(flush) = connection.flush_sync(gio::Cancellable::NONE)
    {
        eprintln!("sending the launch failure notification failed: {flush}");
    }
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

/// The content scale the window is expected to open at: [`expected_scale`] under GTK's font
/// resolution. Registering as the primary instance initialized GTK and its display.
pub(crate) fn expected_content_scale() -> ContentScale {
    session_window::gtk_content_scale(expected_scale())
}

/// The scale at which windows are expected to open: that of a window this process shows, as when
/// its configuration reloads, else the first monitor's. Before its window shows, a process cannot
/// tell which monitor the compositor will open it on, so the first layout sizes the font again
/// for the monitor it opened on.
pub(crate) fn expected_scale() -> FramebufferScale {
    let shown = gtk4::Window::list_toplevels()
        .into_iter()
        .filter_map(|window| window.downcast::<gtk4::Window>().ok())
        .filter(WidgetExt::is_mapped)
        .find_map(|window| window.surface())
        .map(|surface| surface.scale());
    let first_monitor = || {
        gdk::Display::default()
            .and_then(|display| display.monitors().item(0))
            .and_downcast::<gdk::Monitor>()
            .map(|monitor| monitor.scale())
    };
    shown
        .or_else(first_monitor)
        .and_then(FramebufferScale::from_surface_scale)
        .unwrap_or(FramebufferScale::UNSCALED)
}

/// Forwards the profile, the session, the Ask toggle, and the activation token as actions, then
/// the activation itself; the bus delivers them in order, so the running window presents itself
/// with this launch's token.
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
    if launch.settings {
        application.activate_action(OPEN_SETTINGS_ACTION, None);
    }
    if let Some(read) = &launch.summon {
        for warning in &read.skipped {
            application.activate_action(SUMMON_WARNING_ACTION, Some(&warning.to_variant()));
        }
        application.activate_action(ASK_TOGGLE_ACTION, Some(&read.context.to_variant()));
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
        .map_or_default(|session| format!(" to open {session}"));
    let verb = if launch.summon.is_some() {
        "Toggled"
    } else {
        "Raised"
    };
    println!(
        "{verb} the {} window running for port {}{opening}.",
        launch.role.launcher_name(),
        launch.port
    );
    Ok(exit_code)
}

/// Finds the launcher's activation token in the environment block the process started with. GTK's
/// library constructor removes these variables from the live environment before `main`, keeping
/// them only for its own display, which a forwarding launch never opens.
pub(crate) fn activation_token_from_environ(environment: &[u8]) -> Option<ActivationToken> {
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
    let context = gio::SimpleAction::new_stateful(
        CONTEXT_ACTION,
        None,
        &SummonContext::default().to_variant(),
    );
    // Handling `change-state` keeps the bus from setting the state the window publishes.
    context.connect_change_state(|_, _| {});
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
    let open_settings = gio::SimpleAction::new(OPEN_SETTINGS_ACTION, None);
    open_settings.connect_activate(glib::clone!(
        #[strong]
        state,
        move |_, _| state.open_settings()
    ));
    application.add_action(&open_settings);
    if state.role == WindowRole::Ask {
        application.add_action(&ask_toggle_action(state));
        application.add_action(&summon_warning_action());
    }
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
                None => match application.active_window() {
                    Some(window) => window.close(),
                    None => application.quit(),
                },
            }
        }
    ));
    application.add_action(&activation_token);
    application.add_action(&select_profile);
    application.add_action(&context);
    // `mimux-gui open` targets the session window and `mimux-gui quake open` the quake, which the
    // session window runs to show a resumed thread's session outside every project.
    application.add_action(&open_session);
    application.add_action(&quit);
}

/// Writes a warning from a forwarded `mimux-gui ask toggle` to the log.
fn summon_warning_action() -> gio::SimpleAction {
    let warning = gio::SimpleAction::new(SUMMON_WARNING_ACTION, Some(glib::VariantTy::STRING));
    warning.connect_activate(|_, parameter| {
        if let Some(text) = parameter.and_then(glib::Variant::str) {
            tracing::warn!("{text}");
        }
    });
    warning
}

/// Keeps a forwarded `mimux-gui ask toggle` for the activation that follows it.
fn ask_toggle_action(state: &Rc<WindowState>) -> gio::SimpleAction {
    let toggle = gio::SimpleAction::new(
        ASK_TOGGLE_ACTION,
        Some(&SummonContext::static_variant_type()),
    );
    toggle.connect_activate(glib::clone!(
        #[strong]
        state,
        move |_, parameter| {
            let Some(parameter) = parameter else {
                return;
            };
            match SummonContext::try_from(parameter) {
                Ok(context) => {
                    state
                        .ask_toggle
                        .replace(Some(AskToggle { tab: context.tab }));
                }
                Err(error) => eprintln!("ignored a toggle with an invalid context: {error}"),
            }
        }
    ));
    toggle
}

impl WindowState {
    fn open_settings(&self) {
        let window = self.window.borrow().clone();
        if let Some(window) = window {
            window.open_settings();
        } else if let Some(link) = self.link.borrow_mut().as_mut() {
            link.shell.open_settings_when_connected();
        } else {
            self.pending_target.replace(Some(LaunchTarget::Settings));
        }
    }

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
            None => {
                self.pending_target
                    .replace(Some(LaunchTarget::Session(session)));
            }
        }
    }
}

fn present_window(application: &libadwaita::Application, state: &WindowState) {
    let existing = state.window.borrow().clone();
    let Some(window) = existing.or_else(|| build_window(application, state)) else {
        if let Some(window) = application.active_window() {
            if let Some(token) = state.activation_token.take() {
                window.set_startup_id(token.as_ref());
            }
            window.present();
        }
        return;
    };
    let token = state.activation_token.take();
    if token.is_some() {
        eprintln!("raising the window with an activation token");
    } else {
        eprintln!("raising the window without an activation token");
    }
    match state.ask_toggle.take() {
        Some(toggle) => window.toggle_ask(toggle.tab, token.as_ref()),
        None if state.minimized_start.take() => window.present_minimized(),
        None => window.present(token.as_ref()),
    }
}

fn build_window(
    application: &libadwaita::Application,
    state: &WindowState,
) -> Option<Rc<SessionWindow>> {
    let action = |name| {
        application
            .lookup_action(name)
            .and_downcast::<gio::SimpleAction>()
    };
    let actions = session_window::WindowActions {
        profile: action(SELECT_PROFILE_ACTION)?,
        context: action(CONTEXT_ACTION)?,
    };
    let link = state.link.take()?;
    let window = SessionWindow::new(
        application,
        state.role,
        link,
        actions,
        state.launch_timing.take(),
    );
    if let Some(bus) = state.quake_bus.borrow().clone() {
        window.attach_quake_bus(bus);
    }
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
