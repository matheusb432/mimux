//! Holds a desktop's idle suspend off through a weak logind `sleep` block at the login screen,
//! through GNOME's session manager when it runs, and through a logind `sleep` block otherwise, and
//! blocks sleep while agents work through both on GNOME, each on a private bus.

use std::{
    io::{PipeReader, Read as _},
    num::NonZeroUsize,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use anyhow::Context as _;
use mimux_application::ports::IdleSuspendInhibitor as _;
use mimux_infra::desktop_idle_suspend::DesktopIdleSuspendInhibitor;
use mimux_models::{agents::AgentsWorking, system_settings::PowerSource};
use tokio::sync::mpsc;

use super::logind_sleep_inhibitor::start_bus;

const WAIT_MAX: Duration = Duration::from_secs(5);
/// Spaces a test's checks of GNOME's inhibitor for working agents.
const GNOME_INHIBITOR_CHECK_INTERVAL: Duration = Duration::from_millis(50);

#[derive(Debug, Eq, PartialEq)]
struct SessionInhibitCall {
    app_id: String,
    toplevel_xid: u32,
    reason: String,
    flags: u32,
}

/// Stands in for GNOME's session manager, telling the test each inhibitor and its caller's name,
/// and refusing an inhibitor once the test listens for none.
struct FakeSessionManager {
    calls: mpsc::UnboundedSender<(SessionInhibitCall, String)>,
}

#[zbus::interface(name = "org.gnome.SessionManager")]
impl FakeSessionManager {
    #[expect(
        clippy::needless_pass_by_value,
        reason = "zbus hands a method its message header by value"
    )]
    fn inhibit(
        &self,
        app_id: String,
        toplevel_xid: u32,
        reason: String,
        flags: u32,
        #[zbus(header)] header: zbus::message::Header<'_>,
    ) -> zbus::fdo::Result<u32> {
        let caller = header
            .sender()
            .map_or_else(String::new, ToString::to_string);
        let call = SessionInhibitCall {
            app_id,
            toplevel_xid,
            reason,
            flags,
        };
        self.calls
            .send((call, caller))
            .map_err(|error| zbus::fdo::Error::Failed(error.to_string()))?;
        Ok(1)
    }
}

#[derive(Debug, Eq, PartialEq)]
struct LogindInhibitCall {
    what: String,
    who: String,
    why: String,
    mode: String,
}

/// Stands in for logind's inhibitors, handing each caller the write end of a pipe.
struct FakeLogind {
    calls: mpsc::UnboundedSender<(LogindInhibitCall, PipeReader)>,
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
        let (reader, writer) =
            std::io::pipe().map_err(|error| zbus::fdo::Error::Failed(error.to_string()))?;
        let call = LogindInhibitCall {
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
}

async fn serve_logind(
    address: &str,
) -> anyhow::Result<(
    zbus::Connection,
    mpsc::UnboundedReceiver<(LogindInhibitCall, PipeReader)>,
)> {
    let (calls, received) = mpsc::unbounded_channel();
    let connection = zbus::connection::Builder::address(address)?
        .name("org.freedesktop.login1")?
        .serve_at("/org/freedesktop/login1", FakeLogind { calls })?
        .build()
        .await?;
    Ok((connection, received))
}

/// Stands in for logind's `seat0`, naming its active session.
struct FakeSeat {
    active_session: zbus::zvariant::OwnedObjectPath,
}

#[zbus::interface(name = "org.freedesktop.login1.Seat")]
impl FakeSeat {
    #[zbus(property)]
    fn active_session(&self) -> (String, zbus::zvariant::OwnedObjectPath) {
        ("1".to_owned(), self.active_session.clone())
    }
}

/// Stands in for a logind session of `class`.
struct FakeSession {
    class: String,
}

#[zbus::interface(name = "org.freedesktop.login1.Session")]
impl FakeSession {
    #[zbus(property)]
    fn class(&self) -> String {
        self.class.clone()
    }
}

/// Has the stand-in logind on `logind` show a session of `class` in front on `seat0`, such as
/// `greeter` for the login screen.
async fn show_session_in_front(logind: &zbus::Connection, class: &str) -> anyhow::Result<()> {
    let session_path = "/org/freedesktop/login1/session/_31";
    logind
        .object_server()
        .at(
            session_path,
            FakeSession {
                class: class.to_owned(),
            },
        )
        .await?;
    logind
        .object_server()
        .at(
            "/org/freedesktop/login1/seat/seat0",
            FakeSeat {
                active_session: zbus::zvariant::OwnedObjectPath::try_from(session_path)?,
            },
        )
        .await?;
    Ok(())
}

async fn serve_session_manager(
    address: &str,
) -> anyhow::Result<(
    zbus::Connection,
    mpsc::UnboundedReceiver<(SessionInhibitCall, String)>,
)> {
    let (calls, received) = mpsc::unbounded_channel();
    let connection = zbus::connection::Builder::address(address)?
        .name("org.gnome.SessionManager")?
        .serve_at("/org/gnome/SessionManager", FakeSessionManager { calls })?
        .build()
        .await?;
    Ok((connection, received))
}

/// Whether `caller`, whose connection holds GNOME's inhibitor, leaves the bus within [`WAIT_MAX`].
async fn leaves_the_bus(bus: &zbus::Connection, caller: &str) -> bool {
    let gone = tokio::time::timeout(WAIT_MAX, async {
        while has_owner(bus, caller).await? {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        anyhow::Ok(())
    })
    .await;
    matches!(gone, Ok(Ok(())))
}

/// Whether logind's inhibitor file, whose other end is `reader`, closes within [`WAIT_MAX`].
async fn closes(mut reader: PipeReader) -> anyhow::Result<bool> {
    let read = tokio::task::spawn_blocking(move || reader.read(&mut [0; 1]));
    match tokio::time::timeout(WAIT_MAX, read).await {
        Ok(read) => Ok(read?? == 0),
        Err(_still_open) => Ok(false),
    }
}

fn two_agents_working() -> AgentsWorking {
    AgentsWorking::new(NonZeroUsize::MIN.saturating_add(1))
}

fn two_agents_inhibitor() -> SessionInhibitCall {
    SessionInhibitCall {
        app_id: "mimux".to_owned(),
        toplevel_xid: 0,
        reason: "2 agents working".to_owned(),
        flags: 4,
    }
}

fn two_agents_block() -> LogindInhibitCall {
    LogindInhibitCall {
        what: "sleep".to_owned(),
        who: "mimux".to_owned(),
        why: "2 agents working".to_owned(),
        mode: "block".to_owned(),
    }
}

async fn has_owner(bus: &zbus::Connection, name: &str) -> anyhow::Result<bool> {
    Ok(bus
        .call_method(
            Some("org.freedesktop.DBus"),
            "/org/freedesktop/DBus",
            Some("org.freedesktop.DBus"),
            "NameHasOwner",
            &name,
        )
        .await?
        .body()
        .deserialize()?)
}

struct FakePowerSupply(Arc<AtomicBool>);

#[zbus::interface(name = "org.freedesktop.UPower")]
impl FakePowerSupply {
    #[zbus(property)]
    fn on_battery(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}

#[tokio::test]
async fn sleep_policy_tracks_the_power_source_and_defaults_to_external_power() -> anyhow::Result<()>
{
    let (_daemon, system) = start_bus()?;
    let desktop = DesktopIdleSuspendInhibitor::at_addresses(system.clone(), None, None);
    assert_eq!(desktop.power_source().await, PowerSource::PluggedIn);
    let battery = Arc::new(AtomicBool::new(true));
    let _service = zbus::connection::Builder::address(system.as_str())?
        .name("org.freedesktop.UPower")?
        .serve_at(
            "/org/freedesktop/UPower",
            FakePowerSupply(Arc::clone(&battery)),
        )?
        .build()
        .await?;
    assert_eq!(desktop.power_source().await, PowerSource::Battery);
    battery.store(false, Ordering::Relaxed);
    assert_eq!(desktop.power_source().await, PowerSource::PluggedIn);
    Ok(())
}

#[tokio::test]
async fn on_gnome_the_hold_is_a_session_inhibitor_of_suspend_alone_that_goes_with_the_hold()
-> anyhow::Result<()> {
    let (_system_daemon, system) = start_bus()?;
    let (logind, mut logind_calls) = serve_logind(&system).await?;
    show_session_in_front(&logind, "user").await?;
    let (_session_daemon, session) = start_bus()?;
    let (_session_manager, mut received) = serve_session_manager(&session).await?;
    let inhibitor = DesktopIdleSuspendInhibitor::at_addresses(system, Some(session.clone()), None);

    let hold = inhibitor.inhibit().await?;
    let (call, caller) = received.recv().await.context("GNOME saw no inhibitor")?;
    assert_eq!(
        call,
        SessionInhibitCall {
            app_id: "mimux".to_owned(),
            toplevel_xid: 0,
            reason: "a terminal on this computer is in use".to_owned(),
            flags: 4,
        },
        "suspend alone, so the screen still blanks and locks"
    );
    assert!(logind_calls.try_recv().is_err(), "logind was left alone");

    let watcher = zbus::connection::Builder::address(session.as_str())?
        .build()
        .await?;
    assert!(has_owner(&watcher, &caller).await?);
    drop(hold);
    assert!(
        leaves_the_bus(&watcher, &caller).await,
        "the connection that holds GNOME's inhibitor outlived the hold"
    );
    Ok(())
}

#[tokio::test]
async fn while_agents_work_on_gnome_logind_blocks_sleep_and_gnome_holds_its_idle_suspend_off_until_the_hold_drops()
-> anyhow::Result<()> {
    let (_system_daemon, system) = start_bus()?;
    let (_logind, mut logind_calls) = serve_logind(&system).await?;
    let (_session_daemon, session) = start_bus()?;
    let (_session_manager, mut session_calls) = serve_session_manager(&session).await?;
    let inhibitor = DesktopIdleSuspendInhibitor::at_addresses(system, Some(session.clone()), None);

    let hold =
        mimux_application::ports::SleepInhibitor::inhibit(&inhibitor, two_agents_working()).await?;
    let (block, reader) = logind_calls.recv().await.context("logind saw no call")?;
    assert_eq!(block, two_agents_block());
    let (call, caller) = tokio::time::timeout(WAIT_MAX, session_calls.recv())
        .await
        .ok()
        .flatten()
        .context("GNOME saw no inhibitor")?;
    assert_eq!(
        call,
        two_agents_inhibitor(),
        "suspend alone, so the screen still blanks and locks"
    );

    let watcher = zbus::connection::Builder::address(session.as_str())?
        .build()
        .await?;
    assert!(has_owner(&watcher, &caller).await?);
    drop(hold);
    assert!(
        leaves_the_bus(&watcher, &caller).await,
        "the connection that holds GNOME's inhibitor outlived the hold"
    );
    assert!(
        closes(reader).await?,
        "logind's inhibitor file stayed open after the hold dropped"
    );
    Ok(())
}

#[tokio::test]
async fn a_session_manager_that_starts_while_agents_work_is_asked_to_hold_gnomes_idle_suspend_off()
-> anyhow::Result<()> {
    let (_system_daemon, system) = start_bus()?;
    let (_logind, mut logind_calls) = serve_logind(&system).await?;
    let (_session_daemon, session) = start_bus()?;
    let inhibitor = DesktopIdleSuspendInhibitor::at_addresses(system, Some(session.clone()), None)
        .with_gnome_inhibitor_check_interval(GNOME_INHIBITOR_CHECK_INTERVAL);
    let hold =
        mimux_application::ports::SleepInhibitor::inhibit(&inhibitor, two_agents_working()).await?;
    let _block = logind_calls.recv().await.context("logind saw no call")?;

    let (_session_manager, mut session_calls) = serve_session_manager(&session).await?;
    let (call, caller) = tokio::time::timeout(WAIT_MAX, session_calls.recv())
        .await
        .ok()
        .flatten()
        .context("the session manager that started during the hold saw no inhibitor")?;
    assert_eq!(call, two_agents_inhibitor());

    let watcher = zbus::connection::Builder::address(session.as_str())?
        .build()
        .await?;
    assert!(has_owner(&watcher, &caller).await?);
    drop(hold);
    assert!(
        leaves_the_bus(&watcher, &caller).await,
        "the connection that holds GNOME's inhibitor outlived the hold"
    );
    Ok(())
}

#[tokio::test]
async fn a_session_manager_that_replaces_another_while_agents_work_is_asked_to_hold_gnomes_idle_suspend_off()
-> anyhow::Result<()> {
    let (_system_daemon, system) = start_bus()?;
    let (_logind, mut logind_calls) = serve_logind(&system).await?;
    let (_session_daemon, session) = start_bus()?;
    let (logged_out, mut logged_out_calls) = serve_session_manager(&session).await?;
    let inhibitor = DesktopIdleSuspendInhibitor::at_addresses(system, Some(session.clone()), None)
        .with_gnome_inhibitor_check_interval(GNOME_INHIBITOR_CHECK_INTERVAL);
    let hold =
        mimux_application::ports::SleepInhibitor::inhibit(&inhibitor, two_agents_working()).await?;
    let _block = logind_calls.recv().await.context("logind saw no call")?;
    logged_out_calls
        .recv()
        .await
        .context("GNOME saw no inhibitor")?;

    let watcher = zbus::connection::Builder::address(session.as_str())?
        .build()
        .await?;
    logged_out.close().await?;
    assert!(leaves_the_bus(&watcher, "org.gnome.SessionManager").await);
    let (_logged_in, mut logged_in_calls) = serve_session_manager(&session).await?;
    let (call, caller) = tokio::time::timeout(WAIT_MAX, logged_in_calls.recv())
        .await
        .ok()
        .flatten()
        .context("the session manager that replaced the hold's saw no inhibitor")?;
    assert_eq!(call, two_agents_inhibitor());

    assert!(has_owner(&watcher, &caller).await?);
    drop(hold);
    assert!(
        leaves_the_bus(&watcher, &caller).await,
        "the connection that holds GNOME's inhibitor outlived the hold"
    );
    Ok(())
}

#[tokio::test]
async fn while_agents_work_without_gnomes_session_manager_the_logind_block_holds_alone()
-> anyhow::Result<()> {
    let (_system_daemon, system) = start_bus()?;
    let (_logind, mut logind_calls) = serve_logind(&system).await?;
    let (_session_daemon, session) = start_bus()?;
    let inhibitor = DesktopIdleSuspendInhibitor::at_addresses(system, Some(session), None);

    let hold =
        mimux_application::ports::SleepInhibitor::inhibit(&inhibitor, two_agents_working()).await?;
    let (block, reader) = logind_calls.recv().await.context("logind saw no call")?;
    assert_eq!(block, two_agents_block());

    drop(hold);
    assert!(
        closes(reader).await?,
        "logind's inhibitor file stayed open after the hold dropped"
    );
    Ok(())
}

#[tokio::test]
async fn a_session_manager_that_takes_no_inhibitor_leaves_the_logind_block_holding_while_agents_work()
-> anyhow::Result<()> {
    let (_system_daemon, system) = start_bus()?;
    let (_logind, mut logind_calls) = serve_logind(&system).await?;
    let (_session_daemon, session) = start_bus()?;
    let (_session_manager, session_calls) = serve_session_manager(&session).await?;
    drop(session_calls);
    let inhibitor = DesktopIdleSuspendInhibitor::at_addresses(system, Some(session), None);

    let hold =
        mimux_application::ports::SleepInhibitor::inhibit(&inhibitor, two_agents_working()).await?;
    let (block, mut reader) = logind_calls.recv().await.context("logind saw no call")?;
    assert_eq!(block, two_agents_block());
    let mut read = tokio::task::spawn_blocking(move || reader.read(&mut [0; 1]));
    assert!(
        tokio::time::timeout(Duration::from_millis(200), &mut read)
            .await
            .is_err(),
        "the block ended while its hold lived"
    );

    drop(hold);
    let read = tokio::time::timeout(WAIT_MAX, read)
        .await
        .context("the inhibitor file stayed open after the hold dropped")???;
    assert_eq!(read, 0);
    Ok(())
}

#[tokio::test]
async fn without_gnome_the_hold_is_a_logind_sleep_block_until_it_drops() -> anyhow::Result<()> {
    let (_system_daemon, system) = start_bus()?;
    let (_logind, mut logind_calls) = serve_logind(&system).await?;
    let (_session_daemon, session) = start_bus()?;
    let inhibitor = DesktopIdleSuspendInhibitor::at_addresses(system, Some(session), None);

    let hold = inhibitor.inhibit().await?;
    let (call, reader) = logind_calls.recv().await.context("logind saw no call")?;
    assert_eq!(
        call,
        LogindInhibitCall {
            what: "sleep".to_owned(),
            who: "mimux".to_owned(),
            why: "a terminal on this computer is in use".to_owned(),
            mode: "block".to_owned(),
        }
    );

    drop(hold);
    assert!(
        closes(reader).await?,
        "logind's inhibitor file stayed open after the hold dropped"
    );
    Ok(())
}

#[tokio::test]
async fn at_the_login_screen_the_hold_is_a_weak_logind_sleep_block_even_with_gnome_behind_it()
-> anyhow::Result<()> {
    let (_system_daemon, system) = start_bus()?;
    let (logind, mut logind_calls) = serve_logind(&system).await?;
    show_session_in_front(&logind, "greeter").await?;
    let (_session_daemon, session) = start_bus()?;
    let (_session_manager, mut session_calls) = serve_session_manager(&session).await?;
    let inhibitor = DesktopIdleSuspendInhibitor::at_addresses(system, Some(session), None);

    let hold = inhibitor.inhibit().await?;
    let (call, reader) = logind_calls.recv().await.context("logind saw no call")?;
    assert_eq!(
        call,
        LogindInhibitCall {
            what: "sleep".to_owned(),
            who: "mimux".to_owned(),
            why: "a terminal on this computer is in use".to_owned(),
            mode: "block-weak".to_owned(),
        },
        "weak, so a suspend GNOME asks for after someone logs in goes ahead"
    );
    assert!(
        session_calls.try_recv().is_err(),
        "the GNOME session behind the login screen was left alone"
    );

    drop(hold);
    assert!(
        closes(reader).await?,
        "logind's inhibitor file stayed open after the hold dropped"
    );
    Ok(())
}

#[tokio::test]
async fn a_machine_without_a_desktop_this_build_knows_never_idle_suspends() -> anyhow::Result<()> {
    let (_system_daemon, system) = start_bus()?;
    let (_session_daemon, session) = start_bus()?;
    let directory = tempfile::tempdir()?;
    let inhibitor = DesktopIdleSuspendInhibitor::at_addresses(
        system,
        Some(session),
        Some(directory.path().join("hypridle.conf")),
    );

    assert_eq!(inhibitor.idle_suspend().await, None);
    Ok(())
}
