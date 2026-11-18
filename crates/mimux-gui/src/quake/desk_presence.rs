//! The desk's presence, which the quake reports to its server so the server holds Web Push while
//! the owner is active at the desk: whether GNOME Shell's `org.gnome.ScreenSaver` locked the
//! screen, and whether GNOME's session manager says the session went idle, after the owner's idle
//! delay. The quake reports it only while Mimux Shell's `AttentionQuake` names the quake, so the
//! desktop alerts the owner; a desk without GNOME's screen saver or Mimux Shell, such as
//! Hyprland's, reports nothing, so its pushes go out as they would without a desk. [Terminal
//! notifications](../../../../docs/terminal-notifications.md#desk-first) own the rule.

use std::{
    cell::Cell,
    future::Future,
    rc::{Rc, Weak},
    time::Duration,
};

use gtk4::{gio, glib, prelude::*};
use mimux_client::{MimuxClient, RpcError, local_server, request};
use mimux_models::{
    connections::ConfiguredServerPort,
    push_notifications::desk_presence::{DESK_PRESENCE_REPORT_INTERVAL, DeskPresence},
};
use mimux_wire::pb;
use tokio::sync::watch;

use crate::{
    server_access::ServerAccess,
    shell_bus::{SHELL_BUS_NAME, SHELL_INTERFACE, SHELL_PATH},
};

const SCREEN_SAVER_NAME: &str = "org.gnome.ScreenSaver";
const SCREEN_SAVER_PATH: &str = "/org/gnome/ScreenSaver";
const SESSION_MANAGER_NAME: &str = "org.gnome.SessionManager";
const PRESENCE_PATH: &str = "/org/gnome/SessionManager/Presence";
const PRESENCE_INTERFACE: &str = "org.gnome.SessionManager.Presence";
const PROPERTIES_INTERFACE: &str = "org.freedesktop.DBus.Properties";
/// Mimux Shell's property naming the quake whose attention it shows.
const ATTENTION_QUAKE_PROPERTY: &str = "AttentionQuake";
/// `org.gnome.SessionManager.Presence`'s status once the session went idle.
const PRESENCE_STATUS_IDLE: u32 = 3;
/// Bounds reading the screen saver's, the session's, and Mimux Shell's state, which their services
/// answer at once.
const READ_TIMEOUT_MS: i32 = 5000;
/// Bounds one report, which the loopback server answers at once.
const REPORT_DURATION_MAX: Duration = Duration::from_secs(5);

/// What the desk's services last said.
struct DeskSignals {
    /// The quake's application id, which Mimux Shell names while it shows the quake's attention.
    application_id: String,
    /// Absent while no screen saver answers.
    screen_locked: Cell<Option<bool>>,
    session_idle: Cell<bool>,
    /// Whether Mimux Shell shows this quake's attention, so the desktop alerts the owner.
    shell_alerts: Cell<bool>,
    presence: watch::Sender<Option<DeskPresence>>,
}

impl DeskSignals {
    fn publish(&self) {
        let presence = self
            .screen_locked
            .get()
            .filter(|_| self.shell_alerts.get())
            .map(|locked| DeskPresence::from_desk(locked, self.session_idle.get()));
        self.presence.send_if_modified(|current| {
            let changed = *current != presence;
            *current = presence;
            changed
        });
    }

    fn shell_named(&self, named: Option<&str>) {
        self.shell_alerts
            .set(named.is_some_and(|named| named == self.application_id));
        self.publish();
    }
}

/// Follows the desk's presence on the session bus while it lives, on the main context it started
/// on.
pub struct DeskPresenceWatch {
    _subscriptions: [gio::SignalSubscription; 3],
    _shell_subscriptions: [gio::SignalSubscription; 2],
    _signals: Rc<DeskSignals>,
}

impl DeskPresenceWatch {
    /// Follows the screen saver, the session's idleness, and whether Mimux Shell shows the
    /// attention of the quake `application_id` on `connection`, publishing the presence they give
    /// into `presence`, or `None` while no screen saver answers or Mimux Shell shows another
    /// quake's attention or none.
    #[must_use]
    pub fn start(
        connection: &gio::DBusConnection,
        application_id: String,
        presence: watch::Sender<Option<DeskPresence>>,
    ) -> Self {
        let signals = Rc::new(DeskSignals {
            application_id,
            screen_locked: Cell::new(None),
            session_idle: Cell::new(false),
            shell_alerts: Cell::new(false),
            presence,
        });
        let locked = Rc::downgrade(&signals);
        let screen_saver = connection.subscribe_to_signal(
            Some(SCREEN_SAVER_NAME),
            Some(SCREEN_SAVER_NAME),
            Some("ActiveChanged"),
            Some(SCREEN_SAVER_PATH),
            None,
            gio::DBusSignalFlags::NONE,
            move |signal| {
                if let (Some(signals), Some((active,))) =
                    (locked.upgrade(), signal.parameters.get::<(bool,)>())
                {
                    signals.screen_locked.set(Some(active));
                    signals.publish();
                }
            },
        );
        let idle = Rc::downgrade(&signals);
        let session = connection.subscribe_to_signal(
            Some(SESSION_MANAGER_NAME),
            Some(PRESENCE_INTERFACE),
            Some("StatusChanged"),
            Some(PRESENCE_PATH),
            None,
            gio::DBusSignalFlags::NONE,
            move |signal| {
                if let (Some(signals), Some((status,))) =
                    (idle.upgrade(), signal.parameters.get::<(u32,)>())
                {
                    signals.session_idle.set(status == PRESENCE_STATUS_IDLE);
                    signals.publish();
                }
            },
        );
        let owner = Rc::downgrade(&signals);
        let owner_connection = connection.clone();
        let screen_saver_owner = connection.subscribe_to_signal(
            Some("org.freedesktop.DBus"),
            Some("org.freedesktop.DBus"),
            Some("NameOwnerChanged"),
            Some("/org/freedesktop/DBus"),
            Some(SCREEN_SAVER_NAME),
            gio::DBusSignalFlags::NONE,
            move |signal| {
                if let Some((_, _, new_owner)) = signal.parameters.get::<(String, String, String)>()
                {
                    screen_saver_owner_changed(&owner_connection, &owner, &new_owner);
                }
            },
        );
        glib::spawn_future_local(read_desk(connection.clone(), Rc::downgrade(&signals)));
        Self {
            _subscriptions: [screen_saver, session, screen_saver_owner],
            _shell_subscriptions: follow_shell(connection, &signals),
            _signals: signals,
        }
    }
}

/// Follows whether Mimux Shell shows the attention of the quake `signals` names: its
/// `AttentionQuake` as it changes, GNOME Shell leaving and taking the bus, and a read every
/// report interval.
fn follow_shell(
    connection: &gio::DBusConnection,
    signals: &Rc<DeskSignals>,
) -> [gio::SignalSubscription; 2] {
    let shell = Rc::downgrade(signals);
    let shell_properties = connection.subscribe_to_signal(
        Some(SHELL_BUS_NAME),
        Some(PROPERTIES_INTERFACE),
        Some("PropertiesChanged"),
        Some(SHELL_PATH),
        Some(SHELL_INTERFACE),
        gio::DBusSignalFlags::NONE,
        move |signal| {
            let Some(signals) = shell.upgrade() else {
                return;
            };
            let changed = signal.parameters.child_value(1);
            if let Ok(Some(named)) =
                glib::VariantDict::new(Some(&changed)).lookup::<String>(ATTENTION_QUAKE_PROPERTY)
            {
                signals.shell_named(Some(&named));
            }
        },
    );
    let shell_owner = Rc::downgrade(signals);
    let shell_owner_connection = connection.clone();
    let shell_owner_changed = connection.subscribe_to_signal(
        Some("org.freedesktop.DBus"),
        Some("org.freedesktop.DBus"),
        Some("NameOwnerChanged"),
        Some("/org/freedesktop/DBus"),
        Some(SHELL_BUS_NAME),
        gio::DBusSignalFlags::NONE,
        move |signal| {
            if let Some((_, _, new_owner)) = signal.parameters.get::<(String, String, String)>() {
                shell_owner_changed(&shell_owner_connection, &shell_owner, &new_owner);
            }
        },
    );
    glib::spawn_future_local(follow_shell_alerts(
        connection.clone(),
        Rc::downgrade(signals),
    ));
    [shell_properties, shell_owner_changed]
}

/// Forgets the screen saver once it left the bus, and reads the one that took its name.
fn screen_saver_owner_changed(
    connection: &gio::DBusConnection,
    signals: &Weak<DeskSignals>,
    new_owner: &str,
) {
    if !new_owner.is_empty() {
        glib::spawn_future_local(read_desk(connection.clone(), signals.clone()));
        return;
    }
    if let Some(signals) = signals.upgrade() {
        signals.screen_locked.set(None);
        signals.publish();
    }
}

/// Forgets Mimux Shell once GNOME Shell left the bus, and reads the one that took its name.
fn shell_owner_changed(
    connection: &gio::DBusConnection,
    signals: &Weak<DeskSignals>,
    new_owner: &str,
) {
    if !new_owner.is_empty() {
        glib::spawn_future_local(read_shell_alerts(connection.clone(), signals.clone()));
        return;
    }
    if let Some(signals) = signals.upgrade() {
        signals.shell_named(None);
    }
}

/// Reads whether Mimux Shell shows this quake's attention now and at every report interval,
/// which catches a change whose signal was missed, until the watch drops.
async fn follow_shell_alerts(connection: gio::DBusConnection, signals: Weak<DeskSignals>) {
    while signals.strong_count() > 0 {
        read_shell_alerts(connection.clone(), signals.clone()).await;
        glib::timeout_future(DESK_PRESENCE_REPORT_INTERVAL).await;
    }
}

/// Reads whether Mimux Shell's `AttentionQuake` names this quake; an extension that predates it,
/// or none, does not.
async fn read_shell_alerts(connection: gio::DBusConnection, signals: Weak<DeskSignals>) {
    let named = connection
        .call_future(
            Some(SHELL_BUS_NAME),
            SHELL_PATH,
            PROPERTIES_INTERFACE,
            "Get",
            Some(&(SHELL_INTERFACE, ATTENTION_QUAKE_PROPERTY).to_variant()),
            None,
            gio::DBusCallFlags::NO_AUTO_START,
            READ_TIMEOUT_MS,
        )
        .await
        .ok()
        .and_then(|reply| reply.child_value(0).as_variant())
        .and_then(|named| named.get::<String>());
    if let Some(signals) = signals.upgrade() {
        signals.shell_named(named.as_deref());
    }
}

/// Reads whether the screen is locked and the session idle, once the screen saver answers.
async fn read_desk(connection: gio::DBusConnection, signals: Weak<DeskSignals>) {
    let locked = connection
        .call_future(
            Some(SCREEN_SAVER_NAME),
            SCREEN_SAVER_PATH,
            SCREEN_SAVER_NAME,
            "GetActive",
            None,
            None,
            gio::DBusCallFlags::NO_AUTO_START,
            READ_TIMEOUT_MS,
        )
        .await
        .ok()
        .and_then(|reply| reply.get::<(bool,)>());
    // GNOME's session manager runs beside the screen saver; without it the session never idles.
    let idle = connection
        .call_future(
            Some(SESSION_MANAGER_NAME),
            PRESENCE_PATH,
            PROPERTIES_INTERFACE,
            "Get",
            Some(&(PRESENCE_INTERFACE, "status").to_variant()),
            None,
            gio::DBusCallFlags::NO_AUTO_START,
            READ_TIMEOUT_MS,
        )
        .await
        .ok()
        .and_then(|reply| reply.child_value(0).as_variant())
        .and_then(|status| status.get::<u32>())
        .is_some_and(|status| status == PRESENCE_STATUS_IDLE);
    let Some(signals) = signals.upgrade() else {
        return;
    };
    if let Some((locked,)) = locked {
        signals.screen_locked.set(Some(locked));
        signals.session_idle.set(idle);
    } else {
        tracing::info!("GNOME's screen saver did not say whether the screen is locked");
        signals.screen_locked.set(None);
    }
    signals.publish();
}

/// Where the desk's presence goes.
pub trait DeskPresenceSink {
    fn report(&mut self, presence: DeskPresence)
    -> impl Future<Output = anyhow::Result<()>> + Send;
}

/// Reports `presence` as it changes, and repeats it every
/// [`DESK_PRESENCE_REPORT_INTERVAL`] so the server's copy does not expire. Once it becomes
/// `None` it reports the desk away once, so the server sends what it holds, and then nothing until
/// it is known again. Runs until `presence`'s sender drops.
pub async fn report_desk_presence(
    mut presence: watch::Receiver<Option<DeskPresence>>,
    mut sink: impl DeskPresenceSink,
) {
    let mut failing = false;
    let mut reported = false;
    loop {
        let known = *presence.borrow_and_update();
        let current = match known {
            Some(known) => Some(known),
            None if reported => Some(DeskPresence::Away),
            None => None,
        };
        reported = known.is_some();
        if let Some(current) = current {
            let outcome =
                match tokio::time::timeout(REPORT_DURATION_MAX, sink.report(current)).await {
                    Ok(outcome) => outcome,
                    Err(elapsed) => Err(elapsed.into()),
                };
            match outcome {
                Err(error) if !failing => {
                    tracing::info!(
                        error = format!("{error:#}"),
                        "the server did not hear the desk's presence; it pushes as if no one sat there"
                    );
                    failing = true;
                }
                Ok(()) if failing => {
                    tracing::info!("the server hears the desk's presence again");
                    failing = false;
                }
                Err(_) | Ok(()) => {}
            }
        }
        tokio::select! {
            changed = presence.changed() => {
                if changed.is_err() {
                    return;
                }
            }
            () = tokio::time::sleep(DESK_PRESENCE_REPORT_INTERVAL) => {}
        }
    }
}

/// Reports to the loopback server on `port`, connecting again after a failure.
pub struct ServerDeskPresence {
    port: ConfiguredServerPort,
    client: Option<MimuxClient>,
}

impl ServerDeskPresence {
    #[must_use]
    pub const fn new(port: ConfiguredServerPort) -> Self {
        Self { port, client: None }
    }

    async fn client(&mut self) -> anyhow::Result<MimuxClient> {
        if let Some(client) = &self.client {
            return Ok(client.clone());
        }
        let credential = local_server::read_host_credential()?;
        let client = ServerAccess::loopback(self.port.get(), &credential)?
            .connect()
            .await?;
        self.client = Some(client.clone());
        Ok(client)
    }
}

impl DeskPresenceSink for ServerDeskPresence {
    async fn report(&mut self, presence: DeskPresence) -> anyhow::Result<()> {
        let client = self.client().await?;
        let reported = client
            .push_notifications()
            .report_desk_presence(request(pb::ReportDeskPresenceRequest {
                presence: pb::DeskPresence::from(presence).into(),
            }))
            .await
            .map_err(RpcError::from);
        if reported.is_err() {
            self.client = None;
        }
        reported?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use super::*;

    #[derive(Clone, Default)]
    struct RecordingSink {
        reports: Arc<Mutex<Vec<(DeskPresence, tokio::time::Instant)>>>,
        failing: bool,
    }

    impl DeskPresenceSink for RecordingSink {
        fn report(
            &mut self,
            presence: DeskPresence,
        ) -> impl Future<Output = anyhow::Result<()>> + Send {
            self.reports
                .lock()
                .unwrap()
                .push((presence, tokio::time::Instant::now()));
            std::future::ready(if self.failing {
                Err(anyhow::anyhow!("the server is down"))
            } else {
                Ok(())
            })
        }
    }

    fn reported(sink: &RecordingSink, start: tokio::time::Instant) -> Vec<(DeskPresence, u64)> {
        sink.reports
            .lock()
            .unwrap()
            .iter()
            .map(|(presence, at)| (*presence, at.duration_since(start).as_secs()))
            .collect()
    }

    #[tokio::test(start_paused = true)]
    async fn reports_each_change_at_once_and_repeats_it_until_the_desk_is_unknown_then_away_once() {
        let start = tokio::time::Instant::now();
        let (presence, receiver) = watch::channel(None);
        let sink = RecordingSink::default();
        let reporting = tokio::spawn(report_desk_presence(receiver, sink.clone()));
        tokio::time::sleep(Duration::from_secs(40)).await;
        assert!(
            reported(&sink, start).is_empty(),
            "an unknown desk reports nothing"
        );
        presence.send_replace(Some(DeskPresence::Active));
        tokio::time::sleep(Duration::from_secs(65)).await;
        presence.send_replace(Some(DeskPresence::Away));
        tokio::time::sleep(Duration::from_secs(1)).await;
        presence.send_replace(Some(DeskPresence::Active));
        tokio::time::sleep(Duration::from_secs(1)).await;
        presence.send_replace(None);
        tokio::time::sleep(Duration::from_secs(90)).await;
        assert_eq!(
            reported(&sink, start),
            [
                (DeskPresence::Active, 40),
                (DeskPresence::Active, 70),
                (DeskPresence::Active, 100),
                (DeskPresence::Away, 105),
                (DeskPresence::Active, 106),
                (DeskPresence::Away, 107),
            ],
            "an unknown desk reports away once"
        );
        drop(presence);
        reporting.await.unwrap();
    }

    #[tokio::test(start_paused = true)]
    async fn a_failing_server_is_asked_again_at_the_next_repeat() {
        let start = tokio::time::Instant::now();
        let (presence, receiver) = watch::channel(Some(DeskPresence::Active));
        let sink = RecordingSink {
            failing: true,
            ..RecordingSink::default()
        };
        let reporting = tokio::spawn(report_desk_presence(receiver, sink.clone()));
        tokio::time::sleep(Duration::from_secs(61)).await;
        assert_eq!(
            reported(&sink, start),
            [
                (DeskPresence::Active, 0),
                (DeskPresence::Active, 30),
                (DeskPresence::Active, 60),
            ]
        );
        drop(presence);
        reporting.await.unwrap();
    }
}
