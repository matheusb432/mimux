#![cfg(target_os = "linux")]
#![allow(clippy::unwrap_used, reason = "unwrap can be used in test setup")]

//! The quake's `io.github.mimux.Quake1` on a private session bus, called as Mimux's GNOME Shell
//! extension calls it, and its request that the extension's `Shell1` show the quake.

use std::{cell::RefCell, future::Future, path::Path, rc::Rc, time::Duration};

use gtk4::{gio, glib, prelude::*};
use mimux_gui::{
    port_directory,
    quake::{
        dock::{QuakeDock, SummonReason},
        dock_bus::{QuakeDockBus, QuakeWindowLink},
    },
};
use mimux_models::{connections::ConfiguredServerPort, quake::placement::QuakePlacement};

const APPLICATION_ID: &str = "io.github.mimux.Gui.Quake.p7681";
const QUAKE_PATH: &str = "/io/github/mimux/Gui/Quake/p7681";
const QUAKE_INTERFACE: &str = "io.github.mimux.Quake1";
const CALL_TIMEOUT_MS: i32 = 5000;
const SIGNAL_WAIT: Duration = Duration::from_secs(5);

/// Records the summons.
#[derive(Default)]
struct RecordingWindow {
    summons: RefCell<Vec<SummonReason>>,
}

impl QuakeWindowLink for RecordingWindow {
    fn summoned(&self, reason: SummonReason) {
        self.summons.borrow_mut().push(reason);
    }
}

/// A private session bus with the quake's connection and the extension's.
struct Bus {
    _daemon: gio::TestDBus,
    quake: gio::DBusConnection,
    shell: gio::DBusConnection,
}

impl Bus {
    async fn start() -> Self {
        let daemon = gio::TestDBus::new(gio::TestDBusFlags::NONE);
        daemon.up();
        let address = daemon.bus_address().unwrap();
        let connect = || {
            gio::DBusConnection::for_address_future(
                &address,
                gio::DBusConnectionFlags::AUTHENTICATION_CLIENT
                    | gio::DBusConnectionFlags::MESSAGE_BUS_CONNECTION,
                None,
            )
        };
        Self {
            quake: connect().await.unwrap(),
            shell: connect().await.unwrap(),
            _daemon: daemon,
        }
    }

    async fn call_quake(
        &self,
        interface: &str,
        method: &str,
        parameters: glib::Variant,
    ) -> Result<glib::Variant, glib::Error> {
        self.shell
            .call_future(
                self.quake.unique_name().as_deref(),
                QUAKE_PATH,
                interface,
                method,
                Some(&parameters),
                None,
                gio::DBusCallFlags::NONE,
                CALL_TIMEOUT_MS,
            )
            .await
    }

    async fn property(&self, name: &str) -> glib::Variant {
        let reply = self
            .call_quake(
                "org.freedesktop.DBus.Properties",
                "Get",
                (QUAKE_INTERFACE, name).to_variant(),
            )
            .await
            .unwrap();
        reply.child_value(0).as_variant().unwrap()
    }

    /// Collects the quake's `PropertiesChanged`, as changed dictionaries.
    fn watch_properties(&self) -> Rc<RefCell<Vec<glib::VariantDict>>> {
        let changes = Rc::new(RefCell::new(Vec::new()));
        let recorded = Rc::clone(&changes);
        // The subscription lives as long as the test's connection.
        std::mem::forget(self.shell.subscribe_to_signal(
            None,
            Some("org.freedesktop.DBus.Properties"),
            Some("PropertiesChanged"),
            Some(QUAKE_PATH),
            None,
            gio::DBusSignalFlags::NONE,
            move |signal| {
                assert_eq!(signal.parameters.type_().as_str(), "(sa{sv}as)");
                let dictionary = signal.parameters.child_value(1);
                recorded
                    .borrow_mut()
                    .push(glib::VariantDict::new(Some(&dictionary)));
            },
        ));
        changes
    }
}

fn dock(configuration: &Path) -> QuakeDock {
    let port = ConfiguredServerPort::try_new(7681).unwrap();
    let (dock, failure) = QuakeDock::load(configuration, port, QuakePlacement::default());
    assert!(failure.is_none());
    dock
}

fn details(text: &str) -> glib::Variant {
    glib::Variant::tuple_from_iter([
        glib::Variant::parse(Some(glib::VariantTy::VARDICT), text).unwrap()
    ])
}

/// Runs `test` on a main context of its own, which serves the quake's calls as GTK's would.
fn run<F: Future<Output = ()>>(test: impl FnOnce() -> F) {
    let context = glib::MainContext::new();
    context
        .with_thread_default(|| context.block_on(test()))
        .unwrap();
}

async fn until(what: &str, reached: impl Fn() -> bool) {
    let deadline = std::time::Instant::now() + SIGNAL_WAIT;
    while !reached() {
        assert!(
            std::time::Instant::now() < deadline,
            "timed out waiting for {what}"
        );
        glib::timeout_future(Duration::from_millis(10)).await;
    }
}

#[test]
fn the_quake_serves_its_placement_and_names_its_window_once_it_exists() {
    run(|| async {
        let state = tempfile::tempdir().unwrap();
        let bus = Bus::start().await;
        let changes = bus.watch_properties();
        let served = QuakeDockBus::serve(
            &bus.quake,
            APPLICATION_ID,
            dock(&state.path().join("config.toml")),
        )
        .unwrap();
        until("the announced properties", || !changes.borrow().is_empty()).await;
        assert_eq!(
            changes.borrow()[0].lookup::<u32>("Version").unwrap(),
            Some(1)
        );
        assert_eq!(bus.property("Version").await.get::<u32>(), Some(1));
        assert_eq!(bus.property("WindowPath").await.str(), Some("/"));
        let placement = glib::VariantDict::new(Some(&bus.property("Placement").await));
        assert_eq!(
            placement.lookup::<String>("edge").unwrap().as_deref(),
            Some("right")
        );
        assert_eq!(placement.lookup::<f64>("width").unwrap(), Some(0.4));

        served.set_window(3, Rc::new(RecordingWindow::default()));
        let window_path = format!("{QUAKE_PATH}/window/3");
        until("the window's path", || {
            changes.borrow().iter().any(|changed| {
                changed
                    .lookup_value("WindowPath", None)
                    .is_some_and(|path| path.str() == Some(window_path.as_str()))
            })
        })
        .await;
        assert_eq!(
            bus.property("WindowPath").await.str(),
            Some(window_path.as_str())
        );
    });
}

#[test]
fn summons_reach_the_window_and_an_older_extensions_chord_call_fails_at_once() {
    run(|| async {
        let state = tempfile::tempdir().unwrap();
        let bus = Bus::start().await;
        let served = QuakeDockBus::serve(
            &bus.quake,
            APPLICATION_ID,
            dock(&state.path().join("config.toml")),
        )
        .unwrap();
        let window = Rc::new(RecordingWindow::default());
        served.set_window(1, Rc::clone(&window) as Rc<dyn QuakeWindowLink>);

        // An extension loaded before `just update` still asks a focused quake about the toggle
        // chord, and hides it when the call fails.
        let error = bus
            .call_quake(
                QUAKE_INTERFACE,
                "ShortcutPressed",
                details("{'repeat': <true>, 'timestamp': <uint32 7>}"),
            )
            .await
            .unwrap_err();
        assert!(error.matches(gio::DBusError::UnknownMethod), "{error}");

        bus.call_quake(
            QUAKE_INTERFACE,
            "Summoned",
            details("{'reason': <'waiting-agent'>}"),
        )
        .await
        .unwrap();
        assert_eq!(*window.summons.borrow(), [SummonReason::WaitingAgent]);
    });
}

#[test]
fn a_resize_is_remembered_for_its_monitor_and_announced() {
    run(|| async {
        let state = tempfile::tempdir().unwrap();
        let configuration = state.path().join("config.toml");
        let bus = Bus::start().await;
        let _served =
            QuakeDockBus::serve(&bus.quake, APPLICATION_ID, dock(&configuration)).unwrap();
        let changes = bus.watch_properties();
        bus.call_quake(
            QUAKE_INTERFACE,
            "ResizedTo",
            details("{'connector': <'DP-1'>, 'width': <0.5>, 'height': <1.0>}"),
        )
        .await
        .unwrap();
        until("the new placement", || {
            changes
                .borrow()
                .iter()
                .any(|changed| changed.contains("Placement"))
        })
        .await;
        let placement = glib::VariantDict::new(Some(&bus.property("Placement").await));
        let sizes = placement
            .lookup::<std::collections::HashMap<String, (f64, f64)>>("sizes")
            .unwrap()
            .unwrap();
        assert_eq!(sizes.get("DP-1"), Some(&(0.5, 1.0)));
        let port = ConfiguredServerPort::try_new(7681).unwrap();
        assert!(
            port_directory::path(&configuration, port)
                .join("quake-sizes.json")
                .exists()
        );

        let refused = bus
            .call_quake(QUAKE_INTERFACE, "ResizedTo", details("{'width': <0.5>}"))
            .await
            .unwrap_err();
        assert!(refused.matches(gio::DBusError::InvalidArgs), "{refused}");
    });
}

#[test]
fn showing_asks_the_extension_and_says_when_none_answers() {
    run(|| async {
        let state = tempfile::tempdir().unwrap();
        let bus = Bus::start().await;
        let served = QuakeDockBus::serve(
            &bus.quake,
            APPLICATION_ID,
            dock(&state.path().join("config.toml")),
        )
        .unwrap();
        assert!(!served.show_through_shell().await, "no extension runs");

        let shows = Rc::new(RefCell::new(Vec::<glib::VariantDict>::new()));
        let node = gio::DBusNodeInfo::for_xml(
            r#"<node><interface name="io.github.mimux.Shell1">
                 <method name="Show"><arg type="a{sv}" direction="in"/></method>
               </interface></node>"#,
        )
        .unwrap();
        let recorded = Rc::clone(&shows);
        let _registration = bus
            .shell
            .register_object(
                "/io/github/mimux/Shell",
                &node.lookup_interface("io.github.mimux.Shell1").unwrap(),
            )
            .method_call(move |_, _, _, _, _, parameters, invocation| {
                recorded
                    .borrow_mut()
                    .push(glib::VariantDict::new(Some(&parameters.child_value(0))));
                invocation.return_value(None);
            })
            .build()
            .unwrap();
        bus.shell
            .call_future(
                Some("org.freedesktop.DBus"),
                "/org/freedesktop/DBus",
                "org.freedesktop.DBus",
                "RequestName",
                Some(&("org.gnome.Shell", 4u32).to_variant()),
                None,
                gio::DBusCallFlags::NONE,
                CALL_TIMEOUT_MS,
            )
            .await
            .unwrap();

        assert!(served.show_through_shell().await);
        let shows = shows.borrow();
        assert_eq!(shows.len(), 1);
        assert_eq!(
            shows[0]
                .lookup::<String>("application-id")
                .unwrap()
                .as_deref(),
            Some(APPLICATION_ID)
        );
        assert_eq!(
            shows[0].lookup::<String>("reason").unwrap().as_deref(),
            Some("request")
        );
    });
}
