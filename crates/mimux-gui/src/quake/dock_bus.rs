//! The quake's end of its dock in Mimux's GNOME Shell extension: `io.github.mimux.Quake1`, served
//! on the quake's application connection at its object path, and the call that asks the
//! extension's `io.github.mimux.Shell1` to show the quake. [The dock](super::dock) owns what the
//! quake answers.
//!
//! GIO dispatches calls in the main context that served the interface, the GTK main thread's in
//! the quake, so the answers read and change the window directly.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use gtk4::{gio, glib, prelude::*};
use mimux_models::quake::placement::QuakeEdge;

use super::dock::{
    DOCK_CONTRACT_VERSION, QUAKE_INTERFACE, QuakeDock, SHELL_BUS_NAME, SHELL_CALL_TIMEOUT,
    SHELL_INTERFACE, SHELL_PATH, SummonReason,
};

const INTERFACE_XML: &str = r#"<node>
  <interface name="io.github.mimux.Quake1">
    <property name="Version" type="u" access="read"/>
    <property name="WindowPath" type="o" access="read"/>
    <property name="Placement" type="a{sv}" access="read"/>
    <property name="Pinned" type="b" access="read"/>
    <method name="ResizedTo">
      <arg type="a{sv}" name="size" direction="in"/>
    </method>
    <method name="Summoned">
      <arg type="a{sv}" name="details" direction="in"/>
    </method>
  </interface>
</node>"#;
/// Before the quake window exists, as while the recovery window shows, no window is the quake's.
const NO_WINDOW_PATH: &str = "/";
const PROPERTIES_INTERFACE: &str = "org.freedesktop.DBus.Properties";

/// What the quake window does for the extension's calls, once it exists.
pub trait QuakeWindowLink {
    /// The extension showed the quake for `reason`.
    fn summoned(&self, reason: SummonReason);
}

struct DockState {
    connection: gio::DBusConnection,
    path: String,
    dock: RefCell<QuakeDock>,
    window_path: RefCell<String>,
    window: RefCell<Option<Rc<dyn QuakeWindowLink>>>,
    /// Whether the extension served the quake's last show, so a repeated failure logs once.
    shell_answered: Cell<bool>,
}

/// The served interface while the quake runs; dropping it unregisters the object.
pub struct QuakeDockBus {
    application_id: String,
    registration: Option<gio::RegistrationId>,
    state: Rc<DockState>,
}

impl QuakeDockBus {
    /// Serves `Quake1` for the quake `application_id` at its application's object path on
    /// `connection`, and announces every property, so a reader that came first sees them.
    pub fn serve(
        connection: &gio::DBusConnection,
        application_id: &str,
        dock: QuakeDock,
    ) -> Result<Self, glib::Error> {
        let state = Rc::new(DockState {
            connection: connection.clone(),
            path: format!("/{}", application_id.replace('.', "/")),
            dock: RefCell::new(dock),
            window_path: RefCell::new(NO_WINDOW_PATH.to_owned()),
            window: RefCell::default(),
            shell_answered: Cell::new(true),
        });
        let registration = register(&state)?;
        let bus = Self {
            application_id: application_id.to_owned(),
            registration: Some(registration),
            state,
        };
        let placement = bus.state.dock.borrow().placement_variant();
        bus.state.properties_changed(&[
            ("Version", DOCK_CONTRACT_VERSION.to_variant()),
            ("WindowPath", object_path_variant(NO_WINDOW_PATH)),
            ("Placement", placement),
            ("Pinned", false.to_variant()),
        ]);
        Ok(bus)
    }

    /// Names the application's window `window_id` as the quake's, so the extension docks it, and
    /// has `link` answer for it.
    pub fn set_window(&self, window_id: u32, link: Rc<dyn QuakeWindowLink>) {
        let window_path = format!("{}/window/{window_id}", self.state.path);
        self.state.window.replace(Some(link));
        let changed = object_path_variant(&window_path);
        self.state.window_path.replace(window_path);
        self.state.properties_changed(&[("WindowPath", changed)]);
    }

    #[must_use]
    pub fn edge(&self) -> QuakeEdge {
        self.state.dock.borrow().placement().edge
    }

    #[must_use]
    pub fn pinned(&self) -> bool {
        self.state.dock.borrow().pinned()
    }

    /// Pins or unpins the quake, which autohide then leaves shown or hides again.
    pub fn set_pinned(&self, pinned: bool) {
        if self.state.dock.borrow_mut().set_pinned(pinned) {
            tracing::info!(pinned, "pinning the quake");
            self.state
                .properties_changed(&[("Pinned", pinned.to_variant())]);
        }
    }

    /// Asks the extension to show the quake, sliding it in and giving it focus; false when no
    /// extension answered, so the caller presents the window itself.
    pub async fn show_through_shell(&self) -> bool {
        let options = glib::VariantDict::new(None);
        options.insert("application-id", self.application_id.as_str());
        options.insert("reason", "request");
        let timeout_ms = i32::try_from(SHELL_CALL_TIMEOUT.as_millis()).unwrap_or(i32::MAX);
        let reply = self
            .state
            .connection
            .call_future(
                Some(SHELL_BUS_NAME),
                SHELL_PATH,
                SHELL_INTERFACE,
                "Show",
                Some(&glib::Variant::tuple_from_iter([options.end()])),
                None,
                gio::DBusCallFlags::NO_AUTO_START,
                timeout_ms,
            )
            .await;
        let answered = match reply {
            Ok(_) => true,
            Err(error) => {
                if self.state.shell_answered.get() {
                    tracing::info!(
                        %error,
                        "presenting the quake itself, since the GNOME Shell extension did not show it"
                    );
                }
                false
            }
        };
        self.state.shell_answered.set(answered);
        answered
    }
}

impl Drop for QuakeDockBus {
    fn drop(&mut self) {
        if let Some(registration) = self.registration.take() {
            let _ = self.state.connection.unregister_object(registration);
        }
    }
}

impl DockState {
    fn properties_changed(&self, changed: &[(&str, glib::Variant)]) {
        let dict = glib::VariantDict::new(None);
        for (name, value) in changed {
            dict.insert_value(name, value);
        }
        // A tuple holding a `Variant` would box it as `v`, so the arguments are built one by one.
        let parameters = glib::Variant::tuple_from_iter([
            QUAKE_INTERFACE.to_variant(),
            dict.end(),
            Vec::<String>::new().to_variant(),
        ]);
        if let Err(error) = self.connection.emit_signal(
            None,
            &self.path,
            PROPERTIES_INTERFACE,
            "PropertiesChanged",
            Some(&parameters),
        ) {
            tracing::warn!(%error, "the GNOME Shell extension did not hear that the quake changed");
        }
    }

    fn method_call(
        &self,
        method: &str,
        details: &glib::Variant,
        invocation: gio::DBusMethodInvocation,
    ) {
        match method {
            "ResizedTo" => self.resized_to(details, invocation),
            "Summoned" => {
                invocation.return_value(None);
                let window = self.window.borrow().clone();
                if let Some(window) = window {
                    window.summoned(SummonReason::from_variant(details));
                }
            }
            _ => invocation.return_gerror(glib::Error::new(
                gio::DBusError::UnknownMethod,
                "the quake's dock has no such method",
            )),
        }
    }

    /// Remembers a user's resize, then announces the placement that holds it.
    fn resized_to(&self, details: &glib::Variant, invocation: gio::DBusMethodInvocation) {
        let changed = self.dock.borrow_mut().resized_to(details);
        match changed {
            Ok(changed) => {
                invocation.return_value(None);
                if changed {
                    let placement = self.dock.borrow().placement_variant();
                    self.properties_changed(&[("Placement", placement)]);
                }
            }
            Err(error) => invocation.return_gerror(glib::Error::new(
                gio::DBusError::InvalidArgs,
                &error.to_string(),
            )),
        }
    }

    fn property(&self, name: &str) -> glib::Variant {
        match name {
            "Version" => DOCK_CONTRACT_VERSION.to_variant(),
            "WindowPath" => object_path_variant(&self.window_path.borrow()),
            "Placement" => self.dock.borrow().placement_variant(),
            _ => self.dock.borrow().pinned().to_variant(),
        }
    }
}

fn register(state: &Rc<DockState>) -> Result<gio::RegistrationId, glib::Error> {
    let node = gio::DBusNodeInfo::for_xml(INTERFACE_XML)?;
    let interface = node.lookup_interface(QUAKE_INTERFACE).ok_or_else(|| {
        glib::Error::new(
            gio::IOErrorEnum::Failed,
            "the dock interface's description lacks its interface",
        )
    })?;
    let methods = Rc::downgrade(state);
    let properties = Rc::downgrade(state);
    state
        .connection
        .register_object(&state.path, &interface)
        .method_call(move |_, _, _, _, method, parameters, invocation| {
            // GIO checked each call's single `a{sv}` argument against the interface.
            match methods.upgrade() {
                Some(state) => state.method_call(method, &parameters.child_value(0), invocation),
                None => invocation.return_gerror(glib::Error::new(
                    gio::DBusError::Failed,
                    "the quake is closing",
                )),
            }
        })
        .property(move |_, _, _, _, name| {
            properties
                .upgrade()
                .map_or_else(|| false.to_variant(), |state| state.property(name))
        })
        .build()
}

/// `path` as a D-Bus object path, or the root when it is not one.
fn object_path_variant(path: &str) -> glib::Variant {
    glib::variant::ObjectPath::try_from(path)
        .or_else(|_| glib::variant::ObjectPath::try_from(NO_WINDOW_PATH))
        .map_or_else(|_| NO_WINDOW_PATH.to_variant(), |path| path.to_variant())
}
