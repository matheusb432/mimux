//! Inspects and stops a running window through its `GApplication` name on the session bus, without
//! opening a display.

use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

use anyhow::Context as _;
use gtk4::{gio, glib, prelude::*};
use mimux_models::connections::ConfiguredServerPort;

use crate::window_role::{ApplicationId, WindowRole};

const BUS_CALL_TIMEOUT: Duration = Duration::from_secs(5);
const STOP_DURATION_MAX: Duration = Duration::from_secs(10);
const STOP_POLL_INTERVAL: Duration = Duration::from_millis(100);

/// The action every window role exports to close itself.
pub(crate) const QUIT_ACTION: &str = "quit";

enum InstanceState {
    Running { pid: u32 },
    Stopped,
}

pub(crate) fn status(role: WindowRole, port: ConfiguredServerPort) -> anyhow::Result<()> {
    let id = ApplicationId::new(role, port);
    let name = role.launcher_name();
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
pub(crate) fn stop(role: WindowRole, port: ConfiguredServerPort) -> anyhow::Result<()> {
    let id = &ApplicationId::new(role, port);
    let name = role.launcher_name();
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
