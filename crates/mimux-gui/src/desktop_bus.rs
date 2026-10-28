//! The settings picker's session-bus endpoint, `io.github.mimux.Desktop1`, served on the
//! application's connection, so `mimux ghostty settings` drives the session window's desktop.
//!
//! GIO dispatches calls on the GTK main thread, which queues each for the desktop task and
//! answers once the desktop replies or [`REPLY_TIMEOUT`] passes; the desktop emits
//! `StateChanged` from its own thread. The window takes the port's name only while it is free:
//! another process owning it keeps it, and the window carries on without the endpoint.

use gtk4::{gio, glib, prelude::*};
use mimux_gui::desktop::requests::{self, DesktopRequestFailure, DesktopRequestSender};
use mimux_models::connections::ConfiguredServerPort;
use mimux_wire::ghostty::desktop_bus::{self, INTERFACE, PATH, REPLY_TIMEOUT};

use crate::backend::StartedDesktop;

/// The endpoint while the window lives; dropping it releases the name and the object.
pub(crate) struct DesktopBus {
    connection: gio::DBusConnection,
    registration: Option<gio::RegistrationId>,
    owner: Option<gio::OwnerId>,
}

/// Registers the endpoint on `application`'s connection, has `desktop` answer it, and asks for
/// the port's name. The window works without the endpoint, so failures are only logged.
pub(crate) fn serve(
    application: &libadwaita::Application,
    port: ConfiguredServerPort,
    desktop: &mut StartedDesktop,
) -> Option<DesktopBus> {
    let Some(connection) = application.dbus_connection() else {
        eprintln!("warning: the window has no session bus, so the settings picker cannot reach it");
        return None;
    };
    let (sender, requests) = requests::channel(state_changed_signal(connection.clone()));
    let registration = match register(&connection, sender) {
        Ok(registration) => registration,
        Err(error) => {
            eprintln!("warning: the settings picker's endpoint did not register: {error}");
            return None;
        }
    };
    desktop.answer_requests(requests);
    let owner = gio::bus_own_name_on_connection(
        &connection,
        &desktop_bus::name(port.get()),
        gio::BusNameOwnerFlags::DO_NOT_QUEUE,
        |_, name| eprintln!("serving the settings picker as `{name}`"),
        |_, name| {
            eprintln!(
                "warning: `{name}` belongs to another desktop or the session bus closed, so the settings picker cannot reach this window"
            );
        },
    );
    Some(DesktopBus {
        connection,
        registration: Some(registration),
        owner: Some(owner),
    })
}

fn register(
    connection: &gio::DBusConnection,
    requests: DesktopRequestSender,
) -> Result<gio::RegistrationId, glib::Error> {
    let node = gio::DBusNodeInfo::for_xml(&format!(
        r#"<node><interface name="{INTERFACE}"><method name="Execute"><arg type="s" name="input" direction="in"/><arg type="s" direction="out"/></method><signal name="StateChanged"/></interface></node>"#
    ))?;
    let interface = node.lookup_interface(INTERFACE).ok_or_else(|| {
        glib::Error::new(
            gio::IOErrorEnum::Failed,
            "the endpoint's description lacks its interface",
        )
    })?;
    connection
        .register_object(PATH, &interface)
        .method_call(move |_, _, _, _, _, parameters, invocation| {
            // GIO checked the call against the interface, so it is `Execute` with one string.
            let Some((input,)) = parameters.get::<(String,)>() else {
                invocation.return_gerror(glib::Error::new(
                    gio::DBusError::InvalidArgs,
                    "expected one string",
                ));
                return;
            };
            match requests.submit(&input) {
                Ok(answer) => {
                    invocation.return_future_local(async move {
                        let json = glib::future_with_timeout(REPLY_TIMEOUT, answer.json())
                            .await
                            .unwrap_or(Err(DesktopRequestFailure::TimedOut))
                            .map_err(|failure| dbus_error(&failure))?;
                        Ok(Some(json.to_variant()))
                    });
                }
                Err(failure) => invocation.return_gerror(dbus_error(&failure)),
            }
        })
        .build()
}

/// The standard D-Bus error for each failure, which the picker shows with its message.
fn dbus_error(failure: &DesktopRequestFailure) -> glib::Error {
    let error = match failure {
        DesktopRequestFailure::TooLarge | DesktopRequestFailure::Malformed(_) => {
            gio::DBusError::InvalidArgs
        }
        DesktopRequestFailure::Busy => gio::DBusError::LimitsExceeded,
        DesktopRequestFailure::TimedOut => gio::DBusError::Timeout,
        DesktopRequestFailure::Stopped | DesktopRequestFailure::Failed(_) => gio::DBusError::Failed,
    };
    glib::Error::new(error, &failure.to_string())
}

/// Tells pickers to ask for the desktop's state again; the connection sends from any thread.
fn state_changed_signal(connection: gio::DBusConnection) -> impl Fn() + Send + Sync + 'static {
    move || {
        if let Err(error) = connection.emit_signal(None, PATH, INTERFACE, "StateChanged", None) {
            eprintln!("warning: settings pickers did not hear that the desktop changed: {error}");
        }
    }
}

impl Drop for DesktopBus {
    fn drop(&mut self) {
        if let Some(owner) = self.owner.take() {
            gio::bus_unown_name(owner);
        }
        if let Some(registration) = self.registration.take() {
            let _ = self.connection.unregister_object(registration);
        }
    }
}
