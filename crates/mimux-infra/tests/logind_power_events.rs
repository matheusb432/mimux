//! Follows a stand-in logind on a private bus, with its lid, power source, and the session in front
//! on `seat0`, and a stand-in GNOME idle monitor on another, as the server follows this machine's
//! sleeps and shutdowns.

use std::{
    collections::HashMap,
    io::{PipeReader, Read as _},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
    },
    time::Duration,
};

use anyhow::Context as _;
use mimux_application::ports::{PowerEvent, PowerEventSource as _, PowerEvents as _};
use mimux_infra::logind_power_events::{IdleSleep, LogindPowerEventSource};
use mimux_models::{RemoteHostPowerDown, RemoteHostShutdownKind, RemoteHostSleepReason};
use tokio::sync::mpsc;
use zbus::{object_server::SignalEmitter, zvariant::Value};

use super::logind_sleep_inhibitor::start_bus;

const WAIT_MAX: Duration = Duration::from_secs(5);
const LOGIND_PATH: &str = "/org/freedesktop/login1";

#[derive(Debug, Eq, PartialEq)]
struct InhibitCall {
    what: String,
    who: String,
    why: String,
    mode: String,
}

/// Stands in for logind's manager: hands each inhibitor caller the write end of a pipe whose read
/// end the test keeps, unless it is to refuse the next ones, reports the lid, whether the machine
/// is on external power, and the shutdown underway, and emits the signals the test asks for. It
/// suspends on a closed lid, and ignores it on external power, as on a laptop kept on its charger.
struct FakeLogind {
    calls: mpsc::UnboundedSender<(InhibitCall, PipeReader)>,
    refusals: Arc<AtomicUsize>,
    lid_closed: Arc<AtomicBool>,
    on_external_power: Arc<AtomicBool>,
    docked: bool,
    lid_action: &'static str,
    lid_action_on_external_power: &'static str,
    lid_action_docked: &'static str,
    shutdown_type: String,
    delay_max: Duration,
}

#[zbus::interface(name = "org.freedesktop.login1.Manager")]
impl FakeLogind {
    fn inhibit(
        &self,
        what: String,
        who: String,
        why: String,
        mode: String,
    ) -> zbus::fdo::Result<zbus::zvariant::OwnedFd> {
        let refused = self
            .refusals
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |left| {
                left.checked_sub(1)
            })
            .is_ok();
        if refused {
            return Err(zbus::fdo::Error::AccessDenied("refused".to_owned()));
        }
        let (reader, writer) =
            std::io::pipe().map_err(|error| zbus::fdo::Error::Failed(error.to_string()))?;
        let call = InhibitCall {
            what,
            who,
            why,
            mode,
        };
        self.calls
            .send((call, reader))
            .map_err(|error| zbus::fdo::Error::Failed(error.to_string()))?;
        Ok(std::os::fd::OwnedFd::from(writer).into())
    }

    #[zbus(property)]
    fn lid_closed(&self) -> bool {
        self.lid_closed.load(Ordering::Relaxed)
    }

    #[zbus(property)]
    fn docked(&self) -> bool {
        self.docked
    }

    #[zbus(property)]
    fn on_external_power(&self) -> bool {
        self.on_external_power.load(Ordering::Relaxed)
    }

    #[zbus(property)]
    fn handle_lid_switch(&self) -> &'static str {
        self.lid_action
    }

    #[zbus(property)]
    fn handle_lid_switch_external_power(&self) -> &'static str {
        self.lid_action_on_external_power
    }

    #[zbus(property)]
    fn handle_lid_switch_docked(&self) -> &'static str {
        self.lid_action_docked
    }

    #[zbus(property, name = "InhibitDelayMaxUSec")]
    fn inhibit_delay_max(&self) -> u64 {
        u64::try_from(self.delay_max.as_micros()).unwrap_or(u64::MAX)
    }

    #[zbus(property)]
    fn preparing_for_shutdown_with_metadata(&self) -> HashMap<String, Value<'static>> {
        HashMap::from([
            ("preparing".to_owned(), Value::from(true)),
            ("type".to_owned(), Value::from(self.shutdown_type.clone())),
        ])
    }

    #[zbus(signal)]
    async fn prepare_for_sleep(emitter: &SignalEmitter<'_>, start: bool) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn prepare_for_shutdown(emitter: &SignalEmitter<'_>, start: bool) -> zbus::Result<()>;
}

const SESSION_PATH: &str = "/org/freedesktop/login1/session/_32";

/// Stands in for logind's `seat0`, naming its active session.
struct FakeSeat {
    active_session: zbus::zvariant::OwnedObjectPath,
}

#[zbus::interface(name = "org.freedesktop.login1.Seat")]
impl FakeSeat {
    #[zbus(property)]
    fn active_session(&self) -> (String, zbus::zvariant::OwnedObjectPath) {
        ("2".to_owned(), self.active_session.clone())
    }
}

/// Stands in for the session in front, marked idle since the wall-clock microsecond the test sets,
/// or not marked at 0, as logind reports it.
struct FakeSession {
    idle_since_micros: Arc<AtomicU64>,
}

#[zbus::interface(name = "org.freedesktop.login1.Session")]
impl FakeSession {
    #[zbus(property)]
    fn idle_hint(&self) -> bool {
        self.idle_since_micros.load(Ordering::Relaxed) != 0
    }

    #[zbus(property)]
    fn idle_since_hint(&self) -> u64 {
        self.idle_since_micros.load(Ordering::Relaxed)
    }
}

/// Stands in for GNOME's idle monitor, reporting how long nobody used the keyboard.
struct FakeIdleMonitor {
    idle: Duration,
}

#[zbus::interface(name = "org.gnome.Mutter.IdleMonitor")]
impl FakeIdleMonitor {
    fn get_idletime(&self) -> u64 {
        u64::try_from(self.idle.as_millis()).unwrap_or(u64::MAX)
    }
}

struct Logind {
    _daemon: super::logind_sleep_inhibitor::BusDaemon,
    address: String,
    connection: zbus::Connection,
    calls: mpsc::UnboundedReceiver<(InhibitCall, PipeReader)>,
    refusals: Arc<AtomicUsize>,
    lid_closed: Arc<AtomicBool>,
    on_external_power: Arc<AtomicBool>,
    idle_since_micros: Arc<AtomicU64>,
}

impl Logind {
    /// Has the session in front mark itself idle as of `since`.
    fn mark_idle_since(&self, since: jiff::Timestamp) -> anyhow::Result<()> {
        self.idle_since_micros
            .store(u64::try_from(since.as_microsecond())?, Ordering::Relaxed);
        Ok(())
    }

    async fn start(shutdown_type: &str) -> anyhow::Result<Self> {
        let (daemon, address) = start_bus()?;
        let (calls, received) = mpsc::unbounded_channel();
        let refusals = Arc::new(AtomicUsize::new(0));
        let lid_closed = Arc::new(AtomicBool::new(false));
        let on_external_power = Arc::new(AtomicBool::new(false));
        let idle_since_micros = Arc::default();
        let connection = zbus::connection::Builder::address(address.as_str())?
            .name("org.freedesktop.login1")?
            .serve_at(
                LOGIND_PATH,
                FakeLogind {
                    calls,
                    refusals: Arc::clone(&refusals),
                    lid_closed: Arc::clone(&lid_closed),
                    on_external_power: Arc::clone(&on_external_power),
                    docked: false,
                    lid_action: "suspend",
                    lid_action_on_external_power: "ignore",
                    lid_action_docked: "ignore",
                    shutdown_type: shutdown_type.to_owned(),
                    delay_max: WAIT_MAX,
                },
            )?
            .serve_at(
                "/org/freedesktop/login1/seat/seat0",
                FakeSeat {
                    active_session: SESSION_PATH.try_into()?,
                },
            )?
            .serve_at(
                SESSION_PATH,
                FakeSession {
                    idle_since_micros: Arc::clone(&idle_since_micros),
                },
            )?
            .build()
            .await?;
        Ok(Self {
            _daemon: daemon,
            address,
            connection,
            calls: received,
            refusals,
            lid_closed,
            on_external_power,
            idle_since_micros,
        })
    }

    /// The next inhibitor a caller took, with the read end of its file.
    async fn inhibited(&mut self) -> anyhow::Result<(InhibitCall, PipeReader)> {
        tokio::time::timeout(WAIT_MAX, self.calls.recv())
            .await
            .context("no inhibitor was taken")?
            .context("logind stopped")
    }

    async fn emit_sleep(&self, start: bool) -> anyhow::Result<()> {
        let manager = self
            .connection
            .object_server()
            .interface::<_, FakeLogind>(LOGIND_PATH)
            .await?;
        FakeLogind::prepare_for_sleep(manager.signal_emitter(), start).await?;
        Ok(())
    }

    async fn emit_shutdown(&self, start: bool) -> anyhow::Result<()> {
        let manager = self
            .connection
            .object_server()
            .interface::<_, FakeLogind>(LOGIND_PATH)
            .await?;
        FakeLogind::prepare_for_shutdown(manager.signal_emitter(), start).await?;
        Ok(())
    }
}

/// Resolves once nothing holds the inhibitor whose read end `reader` is.
async fn released(mut reader: PipeReader) -> anyhow::Result<()> {
    let read = tokio::task::spawn_blocking(move || reader.read(&mut [0; 1]));
    let read = tokio::time::timeout(WAIT_MAX, read)
        .await
        .context("the inhibitor file stayed open")???;
    anyhow::ensure!(read == 0, "the inhibitor file carried data");
    Ok(())
}

fn delay_inhibitor() -> InhibitCall {
    InhibitCall {
        what: "sleep:shutdown".to_owned(),
        who: "mimux".to_owned(),
        why: "telling the other boxes".to_owned(),
        mode: "delay".to_owned(),
    }
}

#[tokio::test]
async fn a_sleep_waits_for_the_hold_names_gnomes_idle_suspend_and_the_hold_returns_on_wake()
-> anyhow::Result<()> {
    let mut logind = Logind::start("poweroff").await?;
    let (_session_daemon, session) = start_bus()?;
    let _idle_monitor = zbus::connection::Builder::address(session.as_str())?
        .name("org.gnome.Mutter.IdleMonitor")?
        .serve_at(
            "/org/gnome/Mutter/IdleMonitor/Core",
            FakeIdleMonitor {
                idle: Duration::from_hours(1),
            },
        )?
        .build()
        .await?;
    let source = LogindPowerEventSource::at_addresses(
        logind.address.clone(),
        Some(session),
        IdleSleep::After(Duration::from_hours(1)),
    );

    let mut events = source.open().await?;
    let (call, first) = logind.inhibited().await?;
    assert_eq!(call, delay_inhibitor());

    logind.emit_sleep(true).await?;
    let event = tokio::time::timeout(WAIT_MAX, events.next_event()).await??;
    let PowerEvent::GoingDown {
        down,
        hold,
        wait_max,
        ..
    } = event
    else {
        anyhow::bail!("a sleep came as a wake");
    };
    assert_eq!(
        down,
        RemoteHostPowerDown::Sleep(RemoteHostSleepReason::Idle)
    );
    assert_eq!(wait_max, Some(WAIT_MAX), "logind's delay limit");
    drop(hold);
    released(first).await?;

    logind.emit_sleep(false).await?;
    assert!(matches!(
        tokio::time::timeout(WAIT_MAX, events.next_event()).await??,
        PowerEvent::Woke
    ));
    let next = events.next_event();
    tokio::pin!(next);
    let (call, _second) = tokio::select! {
        _ = &mut next => anyhow::bail!("an event came before the hold returned"),
        inhibited = logind.inhibited() => inhibited?,
    };
    assert_eq!(call, delay_inhibitor(), "the machine is held again once up");
    Ok(())
}

#[tokio::test]
async fn a_closed_lid_names_the_sleep_and_a_reboot_the_shutdown() -> anyhow::Result<()> {
    let mut logind = Logind::start("reboot").await?;
    let source =
        LogindPowerEventSource::at_addresses(logind.address.clone(), None, IdleSleep::Unknown);
    let mut events = source.open().await?;
    logind.inhibited().await?;

    let down = async |events: &mut mimux_infra::logind_power_events::LogindPowerEvents| {
        match tokio::time::timeout(WAIT_MAX, events.next_event()).await?? {
            PowerEvent::GoingDown { down, .. } => Ok(down),
            PowerEvent::Woke => anyhow::bail!("a wake instead of going down"),
        }
    };
    logind.emit_sleep(true).await?;
    assert_eq!(
        down(&mut events).await?,
        RemoteHostPowerDown::Sleep(RemoteHostSleepReason::Unknown),
        "without the idle monitor and with the lid open, nothing tells why"
    );
    logind.emit_sleep(false).await?;
    tokio::time::timeout(WAIT_MAX, events.next_event()).await??;

    logind.lid_closed.store(true, Ordering::Relaxed);
    logind.emit_sleep(true).await?;
    assert_eq!(
        down(&mut events).await?,
        RemoteHostPowerDown::Sleep(RemoteHostSleepReason::LidClosed)
    );
    logind.emit_sleep(false).await?;
    tokio::time::timeout(WAIT_MAX, events.next_event()).await??;

    logind.on_external_power.store(true, Ordering::Relaxed);
    logind.emit_sleep(true).await?;
    assert_eq!(
        down(&mut events).await?,
        RemoteHostPowerDown::Sleep(RemoteHostSleepReason::Unknown),
        "on the charger logind ignores the closed lid, so the lid did not sleep the machine"
    );
    logind.emit_sleep(false).await?;
    tokio::time::timeout(WAIT_MAX, events.next_event()).await??;

    logind.emit_shutdown(true).await?;
    assert_eq!(
        down(&mut events).await?,
        RemoteHostPowerDown::Shutdown(RemoteHostShutdownKind::Reboot)
    );
    Ok(())
}

#[tokio::test]
async fn without_gnomes_idle_monitor_a_sleep_moments_after_the_session_marked_itself_idle_is_idle()
-> anyhow::Result<()> {
    let mut logind = Logind::start("poweroff").await?;
    let source =
        LogindPowerEventSource::at_addresses(logind.address.clone(), None, IdleSleep::Unknown);
    let mut events = source.open().await?;
    logind.inhibited().await?;
    let mut sleep_reason = async |logind: &Logind| {
        logind.emit_sleep(true).await?;
        let down = match tokio::time::timeout(WAIT_MAX, events.next_event()).await?? {
            PowerEvent::GoingDown { down, .. } => down,
            PowerEvent::Woke => anyhow::bail!("a wake instead of going down"),
        };
        logind.emit_sleep(false).await?;
        tokio::time::timeout(WAIT_MAX, events.next_event()).await??;
        anyhow::Ok(down)
    };

    logind.mark_idle_since(jiff::Timestamp::now())?;
    assert_eq!(
        sleep_reason(&logind).await?,
        RemoteHostPowerDown::Sleep(RemoteHostSleepReason::Idle)
    );

    logind.mark_idle_since(jiff::Timestamp::now() - jiff::SignedDuration::from_mins(10))?;
    assert_eq!(
        sleep_reason(&logind).await?,
        RemoteHostPowerDown::Sleep(RemoteHostSleepReason::Unknown),
        "a mark left from an earlier suspend does not name this one"
    );
    Ok(())
}

#[tokio::test]
async fn an_inhibitor_logind_refuses_after_a_wake_is_asked_for_again_before_the_next_sleep()
-> anyhow::Result<()> {
    let mut logind = Logind::start("poweroff").await?;
    let source =
        LogindPowerEventSource::at_addresses(logind.address.clone(), None, IdleSleep::Unknown);
    let mut events = source.open().await?;
    logind.inhibited().await?;
    logind.emit_sleep(true).await?;
    tokio::time::timeout(WAIT_MAX, events.next_event()).await??;

    logind.refusals.store(2, Ordering::Relaxed);
    logind.emit_sleep(false).await?;
    assert!(matches!(
        tokio::time::timeout(WAIT_MAX, events.next_event()).await??,
        PowerEvent::Woke
    ));
    let next = events.next_event();
    tokio::pin!(next);
    let (call, _held) = tokio::select! {
        _ = &mut next => anyhow::bail!("an event came before the hold returned"),
        inhibited = logind.inhibited() => inhibited?,
    };
    assert_eq!(call, delay_inhibitor());
    assert_eq!(
        logind.refusals.load(Ordering::Relaxed),
        0,
        "the hold came on the third ask"
    );
    Ok(())
}

#[tokio::test]
async fn losing_loginds_bus_fails_the_events_and_lets_go_of_the_inhibitor() -> anyhow::Result<()> {
    let mut logind = Logind::start("poweroff").await?;
    let source =
        LogindPowerEventSource::at_addresses(logind.address.clone(), None, IdleSleep::Unknown);
    let mut events = source.open().await?;
    let (_, inhibitor) = logind.inhibited().await?;
    let Logind {
        _daemon: daemon, ..
    } = logind;
    drop(daemon);

    let ended = tokio::time::timeout(WAIT_MAX, events.next_event()).await?;
    assert!(ended.is_err(), "the events outlived logind's bus");
    released(inhibitor).await?;
    Ok(())
}

#[tokio::test]
async fn a_machine_without_logind_has_no_power_events() {
    let directory = tempfile::tempdir().unwrap();
    let address = format!("unix:path={}", directory.path().join("no-bus").display());
    let source = LogindPowerEventSource::at_addresses(address, None, IdleSleep::Unknown);

    assert!(source.open().await.is_err());
}
