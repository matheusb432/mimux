#![cfg(target_os = "linux")]
#![allow(clippy::unwrap_used, reason = "unwrap can be used in test setup")]

//! The quake's `io.github.mimux.Quake1` on a private session bus, called as Mimux's GNOME Shell
//! extension calls it, its request that the extension's `Shell1` show the quake, and its probe of
//! whether the extension runs.

use std::{cell::RefCell, future::Future, path::Path, rc::Rc, time::Duration};

use gtk4::{gio, glib, prelude::*};
use mimux_gui::{
    port_directory,
    quake::{
        attention::AttentionAnswer,
        desk_presence::DeskPresenceWatch,
        dock::{QuakeDock, SummonReason},
        dock_bus::{QuakeDockBus, QuakeWindowLink},
    },
    shell_bus,
    window_shell::agents::desk_attention::{DeskAttentionId, DeskAttentionRefusal},
};
use mimux_models::{
    connections::ConfiguredServerPort, push_notifications::desk_presence::DeskPresence,
    quake::placement::QuakePlacement,
};

const APPLICATION_ID: &str = "io.github.mimux.Gui.Quake.p7681";
const QUAKE_PATH: &str = "/io/github/mimux/Gui/Quake/p7681";
const QUAKE_INTERFACE: &str = "io.github.mimux.Quake1";
const SHELL_PATH: &str = "/io/github/mimux/Shell";
const CALL_TIMEOUT_MS: i32 = 5000;
const SIGNAL_WAIT: Duration = Duration::from_secs(5);

/// Records the summons and refuses every answer and show.
#[derive(Default)]
struct RecordingWindow {
    summons: RefCell<Vec<SummonReason>>,
}

impl QuakeWindowLink for RecordingWindow {
    fn summoned(&self, reason: SummonReason) {
        self.summons.borrow_mut().push(reason);
    }

    fn answer_agent(&self, _answer: AttentionAnswer) -> Result<(), DeskAttentionRefusal> {
        Err(DeskAttentionRefusal::Absent)
    }

    fn show_agent(&self, _id: &DeskAttentionId) -> Result<(), DeskAttentionRefusal> {
        Err(DeskAttentionRefusal::Absent)
    }
}

/// A private session bus with the quake's connection, the extension's, and the screen saver's.
struct Bus {
    _daemon: gio::TestDBus,
    quake: gio::DBusConnection,
    shell: gio::DBusConnection,
    screen_saver: gio::DBusConnection,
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
            screen_saver: connect().await.unwrap(),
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

#[test]
fn probing_mimux_shell_succeeds_only_while_gnome_shell_serves_its_interface() {
    run(|| async {
        let bus = Bus::start().await;
        assert!(
            shell_bus::probe_shell(&bus.quake).await.is_err(),
            "no GNOME Shell runs"
        );

        own_name(&bus.shell, "org.gnome.Shell").await;
        assert!(
            shell_bus::probe_shell(&bus.quake).await.is_err(),
            "GNOME Shell runs without the extension"
        );

        let _registration = serve_shell_attention(&bus.shell, Rc::default()).await;
        shell_bus::probe_shell(&bus.quake).await.unwrap();
    });
}

/// Serves `org.gnome.ScreenSaver` on `connection` and takes its name, answering `GetActive`
/// with `locked`.
async fn serve_screen_saver(
    connection: &gio::DBusConnection,
    locked: Rc<std::cell::Cell<bool>>,
) -> gio::RegistrationId {
    let node = gio::DBusNodeInfo::for_xml(
        r#"<node><interface name="org.gnome.ScreenSaver">
             <method name="GetActive"><arg type="b" direction="out"/></method>
             <signal name="ActiveChanged"><arg type="b"/></signal>
           </interface></node>"#,
    )
    .unwrap();
    let registration = connection
        .register_object(
            "/org/gnome/ScreenSaver",
            &node.lookup_interface("org.gnome.ScreenSaver").unwrap(),
        )
        .method_call(move |_, _, _, _, _, _, invocation| {
            invocation.return_value(Some(&(locked.get(),).to_variant()));
        })
        .build()
        .unwrap();
    own_name(connection, "org.gnome.ScreenSaver").await;
    registration
}

/// Serves Mimux Shell's `AttentionQuake` on `connection` and takes GNOME Shell's name, naming
/// the quake `named` holds.
async fn serve_shell_attention(
    connection: &gio::DBusConnection,
    named: Rc<RefCell<String>>,
) -> gio::RegistrationId {
    let node = gio::DBusNodeInfo::for_xml(
        r#"<node><interface name="io.github.mimux.Shell1">
             <property name="AttentionQuake" type="s" access="read"/>
           </interface></node>"#,
    )
    .unwrap();
    let registration = connection
        .register_object(
            SHELL_PATH,
            &node.lookup_interface("io.github.mimux.Shell1").unwrap(),
        )
        .property(move |_, _, _, _, _| named.borrow().to_variant())
        .build()
        .unwrap();
    own_name(connection, "org.gnome.Shell").await;
    registration
}

/// Announces that Mimux Shell now shows the attention of the quake `named`.
fn announce_attention_quake(connection: &gio::DBusConnection, named: &str) {
    let changed = glib::VariantDict::new(None);
    changed.insert("AttentionQuake", named);
    connection
        .emit_signal(
            None,
            SHELL_PATH,
            "org.freedesktop.DBus.Properties",
            "PropertiesChanged",
            Some(&glib::Variant::tuple_from_iter([
                "io.github.mimux.Shell1".to_variant(),
                changed.end(),
                Vec::<String>::new().to_variant(),
            ])),
        )
        .unwrap();
}

async fn own_name(connection: &gio::DBusConnection, name: &str) {
    connection
        .call_future(
            Some("org.freedesktop.DBus"),
            "/org/freedesktop/DBus",
            "org.freedesktop.DBus",
            "RequestName",
            Some(&(name, 4u32).to_variant()),
            None,
            gio::DBusCallFlags::NONE,
            CALL_TIMEOUT_MS,
        )
        .await
        .unwrap();
}

async fn release_name(connection: &gio::DBusConnection, name: &str) {
    connection
        .call_future(
            Some("org.freedesktop.DBus"),
            "/org/freedesktop/DBus",
            "org.freedesktop.DBus",
            "ReleaseName",
            Some(&(name,).to_variant()),
            None,
            gio::DBusCallFlags::NONE,
            CALL_TIMEOUT_MS,
        )
        .await
        .unwrap();
}

#[test]
fn the_desk_is_known_only_while_mimux_shell_shows_this_quakes_attention() {
    run(|| async {
        let bus = Bus::start().await;
        let (presence, followed) = tokio::sync::watch::channel(None);
        let _watch = DeskPresenceWatch::start(&bus.quake, APPLICATION_ID.to_owned(), presence);
        let locked = Rc::new(std::cell::Cell::new(false));
        let _screen_saver = serve_screen_saver(&bus.screen_saver, Rc::clone(&locked)).await;
        glib::timeout_future(Duration::from_millis(200)).await;
        assert_eq!(*followed.borrow(), None, "no Mimux Shell answers");

        let named = Rc::new(RefCell::new(APPLICATION_ID.to_owned()));
        let _shell = serve_shell_attention(&bus.shell, Rc::clone(&named)).await;
        until("Mimux Shell to show the quake's attention", || {
            *followed.borrow() == Some(DeskPresence::Active)
        })
        .await;

        "io.github.mimux.Gui.Quake.p7682".clone_into(&mut named.borrow_mut());
        announce_attention_quake(&bus.shell, "io.github.mimux.Gui.Quake.p7682");
        until("another quake's attention", || followed.borrow().is_none()).await;
        APPLICATION_ID.clone_into(&mut named.borrow_mut());
        announce_attention_quake(&bus.shell, APPLICATION_ID);
        until("this quake's attention again", || {
            *followed.borrow() == Some(DeskPresence::Active)
        })
        .await;

        release_name(&bus.shell, "org.gnome.Shell").await;
        until("GNOME Shell to leave", || followed.borrow().is_none()).await;
        own_name(&bus.shell, "org.gnome.Shell").await;
        until("GNOME Shell to return", || {
            *followed.borrow() == Some(DeskPresence::Active)
        })
        .await;
    });
}

#[test]
fn the_desk_is_away_while_the_screen_is_locked_and_unknown_without_a_screen_saver() {
    run(|| async {
        let bus = Bus::start().await;
        let named = Rc::new(RefCell::new(APPLICATION_ID.to_owned()));
        let _shell = serve_shell_attention(&bus.shell, named).await;
        let (presence, followed) = tokio::sync::watch::channel(None);
        let _watch = DeskPresenceWatch::start(&bus.quake, APPLICATION_ID.to_owned(), presence);
        glib::timeout_future(Duration::from_millis(200)).await;
        assert_eq!(*followed.borrow(), None, "no screen saver answers");

        let locked = Rc::new(std::cell::Cell::new(false));
        let registration = serve_screen_saver(&bus.screen_saver, Rc::clone(&locked)).await;
        until("the desk's presence", || {
            *followed.borrow() == Some(DeskPresence::Active)
        })
        .await;

        locked.set(true);
        bus.screen_saver
            .emit_signal(
                None,
                "/org/gnome/ScreenSaver",
                "org.gnome.ScreenSaver",
                "ActiveChanged",
                Some(&(true,).to_variant()),
            )
            .unwrap();
        until("the locked screen", || {
            *followed.borrow() == Some(DeskPresence::Away)
        })
        .await;

        bus.screen_saver.unregister_object(registration).unwrap();
        release_name(&bus.screen_saver, "org.gnome.ScreenSaver").await;
        until("the screen saver to leave", || followed.borrow().is_none()).await;
    });
}
