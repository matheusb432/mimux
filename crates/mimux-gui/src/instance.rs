//! Inspects and stops a running window through its `GApplication` name on the session bus, without
//! opening a display, reads which window has focus for Ask and pending sessions, and launches
//! the port's quake window to show a session.

use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

use anyhow::Context as _;
use gtk4::{gdk, gio, glib, prelude::*};
use mimux_gui::{
    desktop,
    server_access::ServerAccess,
    summon_context::{SummonContext, SummonContextError},
};
use mimux_models::{HostSession, connections::ConfiguredServerPort};

use crate::{
    application::CONTEXT_ACTION,
    window_role::{ApplicationId, WindowKind, WindowRole},
};

const BUS_CALL_TIMEOUT: Duration = Duration::from_secs(5);
/// The reply to `org.gtk.Actions.Describe`: whether the action is enabled, its parameter type,
/// and its state, empty for a stateless action.
const DESCRIBE_REPLY_TYPE: &str = "((bgav))";
const STOP_DURATION_MAX: Duration = Duration::from_secs(10);
const STOP_POLL_INTERVAL: Duration = Duration::from_millis(100);

/// The action every window role exports to close itself.
pub(crate) const QUIT_ACTION: &str = "quit";

enum InstanceState {
    Running { pid: u32 },
    Stopped,
}

pub(crate) fn status(kind: WindowKind, port: ConfiguredServerPort) -> anyhow::Result<()> {
    let id = ApplicationId::new(kind, port);
    let name = kind.launcher_name();
    match state(&session_bus()?, &id)? {
        InstanceState::Running { pid } => {
            println!("The {name} window for port {port} is running (pid {pid}, {id}).");
        }
        InstanceState::Stopped => println!("No {name} window is running for port {port}."),
    }
    Ok(())
}

/// Asks the window to quit and waits until it releases its name, so a following launch starts a
/// new window instead of raising the closing one.
pub(crate) fn stop(kind: WindowKind, port: ConfiguredServerPort) -> anyhow::Result<()> {
    let id = &ApplicationId::new(kind, port);
    let name = kind.launcher_name();
    let bus = session_bus()?;
    let InstanceState::Running { pid } = state(&bus, id)? else {
        println!("No {name} window is running for port {port}.");
        return Ok(());
    };
    let parameters = (
        QUIT_ACTION,
        Vec::<glib::Variant>::new(),
        HashMap::<String, glib::Variant>::new(),
    )
        .to_variant();
    call(
        &bus,
        id.as_str(),
        &id.object_path(),
        "org.gtk.Actions",
        "Activate",
        &parameters,
    )
    .context("asking the window to quit")?;
    let deadline = Instant::now() + STOP_DURATION_MAX;
    while matches!(state(&bus, id)?, InstanceState::Running { .. }) {
        anyhow::ensure!(
            Instant::now() < deadline,
            "the {name} window for port {port} (pid {pid}) did not quit within {} seconds",
            STOP_DURATION_MAX.as_secs()
        );
        std::thread::sleep(STOP_POLL_INTERVAL);
    }
    println!("Stopped the {name} window for port {port}.");
    Ok(())
}

/// What a shortcut read of the port's windows.
pub(crate) struct SummonRead {
    /// The context of the session or quake window that has focus; the default, naming no tab,
    /// when neither runs with focus.
    pub context: SummonContext,
    /// Why each window skipped, whose context was not read, was skipped.
    pub skipped: Vec<String>,
}

/// Reads the context of the port's session or quake window that has focus, as its `context`
/// action publishes it. A window that does not answer is skipped, so the Ask window still toggles,
/// and named among the read's warnings for the Ask window's log.
pub(crate) fn summon_context(port: ConfiguredServerPort) -> anyhow::Result<SummonRead> {
    let bus = session_bus()?;
    let mut skipped = Vec::new();
    for role in [WindowRole::Main, WindowRole::Quake] {
        let id = ApplicationId::new(role, port);
        if matches!(state(&bus, &id)?, InstanceState::Stopped) {
            continue;
        }
        let reply = call(
            &bus,
            id.as_str(),
            &id.object_path(),
            "org.gtk.Actions",
            "Describe",
            &(CONTEXT_ACTION,).to_variant(),
        );
        match context_from_description(reply) {
            Ok(context) if context.window_active => return Ok(SummonRead { context, skipped }),
            Ok(_) => {}
            Err(error) => {
                let warning = format!(
                    "skipped the {} window, whose context was not read: {error}",
                    role.launcher_name()
                );
                eprintln!("mimux-gui: {warning}");
                skipped.push(warning);
            }
        }
    }
    Ok(SummonRead {
        context: SummonContext::default(),
        skipped,
    })
}

/// Reads the same agents and thread history as the quake, even when no window runs.
pub(crate) fn pending_session(port: ConfiguredServerPort) -> anyhow::Result<Option<HostSession>> {
    let focused = summon_context(port)?.context.tab;
    let access = ServerAccess::for_port(port)?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .context("starting the connection runtime")?;
    runtime.block_on(desktop::pending_session(
        &access,
        focused.as_ref().map(|tab| &tab.session),
    ))
}

/// Why a window's `context` action was not read.
#[derive(Debug, thiserror::Error)]
enum WindowContextError {
    #[error("it has no context action, as a window started before the Ask window existed")]
    NoContextAction,
    #[error("describing its context action failed: {0}")]
    Unanswered(glib::Error),
    #[error("it described its context action as `{0}`")]
    Description(String),
    #[error("its context action has no state")]
    Stateless,
    #[error(transparent)]
    State(#[from] SummonContextError),
}

/// Decodes a window's reply to `org.gtk.Actions.Describe` for its `context` action.
fn context_from_description(
    reply: Result<glib::Variant, glib::Error>,
) -> Result<SummonContext, WindowContextError> {
    let reply = reply.map_err(|error| {
        if error.matches(gio::DBusError::InvalidArgs) {
            WindowContextError::NoContextAction
        } else {
            WindowContextError::Unanswered(error)
        }
    })?;
    let description = || WindowContextError::Description(reply.type_().to_string());
    if reply.type_().as_str() != DESCRIBE_REPLY_TYPE {
        return Err(description());
    }
    let state = reply.child_value(0).child_value(2);
    if state.n_children() != 1 {
        return Err(WindowContextError::Stateless);
    }
    let state = state.child_value(0).as_variant().ok_or_else(description)?;
    Ok(SummonContext::try_from(&state)?)
}

/// Shows `session` in the port's quake window as `mimux-gui quake open` does: launches the quake's
/// launcher entry, which the GNOME Shell extension launches too, with `display`'s launch context,
/// whose activation token lets the quake raise itself. A running quake adds and shows the session,
/// and otherwise a new quake starts and shows it once it restored its own.
pub(crate) fn open_in_quake(
    port: ConfiguredServerPort,
    session: &HostSession,
    display: &gdk::Display,
) -> anyhow::Result<()> {
    let entry = format!(
        "applications/{}.desktop",
        ApplicationId::new(WindowRole::Quake, port)
    );
    let keys = glib::KeyFile::new();
    keys.load_from_data_dirs(&entry, glib::KeyFileFlags::NONE)
        .with_context(|| format!("reading the quake window's launcher entry `{entry}`"))?;
    let launch = keys
        .string("Desktop Entry", "Exec")
        .with_context(|| format!("reading what the launcher entry `{entry}` runs"))?;
    let quake = gio::AppInfo::create_from_commandline(
        quake_open_commandline(&launch, session),
        Some(WindowRole::Quake.launcher_name()),
        gio::AppInfoCreateFlags::SUPPORTS_STARTUP_NOTIFICATION,
    )
    .context("preparing the quake window's launch")?;
    quake
        .launch(&[], Some(&display.app_launch_context()))
        .context("launching the quake window")
}

/// The quake entry's `launch` command, which starts or raises the quake, extended to open
/// `session` there.
fn quake_open_commandline(launch: &str, session: &HostSession) -> String {
    let quote = |word: &str| glib::shell_quote(word).to_string_lossy().into_owned();
    let host = session
        .host()
        .map_or_default(|host| format!(" --host {}", quote(host.as_ref())));
    format!("{launch} open{host} -- {}", quote(session.name().as_ref()))
}

fn session_bus() -> anyhow::Result<gio::DBusConnection> {
    gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE)
        .context("connecting to the session bus")
}

fn state(bus: &gio::DBusConnection, id: &ApplicationId) -> anyhow::Result<InstanceState> {
    let name = (id.as_str(),).to_variant();
    let owned = call_daemon(bus, "NameHasOwner", &name)?
        .get::<(bool,)>()
        .context("the bus answered NameHasOwner with an unexpected type")?
        .0;
    if !owned {
        return Ok(InstanceState::Stopped);
    }
    match call_daemon(bus, "GetConnectionUnixProcessID", &name) {
        Ok(reply) => Ok(InstanceState::Running {
            pid: reply
                .get::<(u32,)>()
                .context("the bus answered GetConnectionUnixProcessID with an unexpected type")?
                .0,
        }),
        // The window released its name between the two calls.
        Err(error) if error.matches(gio::DBusError::NameHasNoOwner) => Ok(InstanceState::Stopped),
        Err(error) => Err(error).context("reading the window's process id"),
    }
}

fn call_daemon(
    bus: &gio::DBusConnection,
    method: &str,
    parameters: &glib::Variant,
) -> Result<glib::Variant, glib::Error> {
    call(
        bus,
        "org.freedesktop.DBus",
        "/org/freedesktop/DBus",
        "org.freedesktop.DBus",
        method,
        parameters,
    )
}

fn call(
    bus: &gio::DBusConnection,
    destination: &str,
    path: &str,
    interface: &str,
    method: &str,
    parameters: &glib::Variant,
) -> Result<glib::Variant, glib::Error> {
    let timeout_ms = i32::try_from(BUS_CALL_TIMEOUT.as_millis()).unwrap_or(i32::MAX);
    bus.call_sync(
        Some(destination),
        path,
        interface,
        method,
        Some(parameters),
        None,
        gio::DBusCallFlags::NO_AUTO_START,
        timeout_ms,
        gio::Cancellable::NONE,
    )
}

#[cfg(test)]
mod tests {
    use clap::Parser as _;
    use mimux_models::{RemoteHost, SessionName};

    use super::*;
    use crate::invocation::{Command, Invocation, QuakeArguments, QuakeCommand};

    fn reply(text: &str) -> glib::Variant {
        glib::Variant::parse(None, text).unwrap()
    }

    #[test]
    fn a_context_description_decodes_to_the_published_context() {
        let context = context_from_description(Ok(reply(
            "((true, signature '', [<(true, '', 'alpha', 'ALP')>]),)",
        )))
        .unwrap();
        assert!(context.window_active);
        let tab = context.tab.unwrap();
        assert_eq!(tab.session.to_string(), "alpha");
        assert_eq!(tab.project.unwrap().to_string(), "ALP");
    }

    #[test]
    fn a_description_without_a_context_says_why() {
        let absent = Err(glib::Error::new(
            gio::DBusError::InvalidArgs,
            "The named action ('context') does not exist.",
        ));
        assert!(matches!(
            context_from_description(absent),
            Err(WindowContextError::NoContextAction)
        ));
        let unanswered = Err(glib::Error::new(gio::DBusError::NoReply, "timed out"));
        assert!(matches!(
            context_from_description(unanswered),
            Err(WindowContextError::Unanswered(_))
        ));
        assert!(matches!(
            context_from_description(Ok(reply("('context',)"))),
            Err(WindowContextError::Description(found)) if found == "(s)"
        ));
        assert!(matches!(
            context_from_description(Ok(reply("((true, signature '', @av []),)"))),
            Err(WindowContextError::Stateless)
        ));
        assert!(matches!(
            context_from_description(Ok(reply("((true, signature '', [<'alpha'>]),)"))),
            Err(WindowContextError::State(SummonContextError::Type(_)))
        ));
    }

    #[test]
    fn the_quake_entrys_launch_opens_the_session_there() {
        let session = HostSession::remote(
            RemoteHost::try_new("gus".to_owned()).unwrap(),
            SessionName::try_new("-dash".to_owned()).unwrap(),
        );
        let launch = "env MIMUX_CONFIG=/home/dev/config.toml /opt/mimux-gui --port 7681 quake";

        let commandline = quake_open_commandline(launch, &session);

        let arguments = glib::shell_parse_argv(&commandline).unwrap();
        let program = arguments.iter().skip(2);
        let opened = match Invocation::try_parse_from(program).unwrap().command {
            Some(Command::Quake(QuakeArguments {
                command: Some(QuakeCommand::Open(arguments)),
                ..
            })) => Some(arguments.into_session()),
            _ => None,
        };
        assert_eq!(opened, Some(session), "{commandline}");
    }
}
