//! Holds a desktop's idle suspend off through GNOME's session manager when it runs, and through a
//! logind `sleep` block otherwise, each on a private bus.

use std::{
    io::{PipeReader, Read as _},
    time::Duration,
};

use anyhow::Context as _;
use mimux_application::ports::IdleSuspendInhibitor as _;
use mimux_infra::desktop_idle_suspend::DesktopIdleSuspendInhibitor;
use tokio::sync::mpsc;

use super::logind_sleep_inhibitor::start_bus;

const WAIT_MAX: Duration = Duration::from_secs(5);

#[derive(Debug, Eq, PartialEq)]
struct SessionInhibitCall {
    app_id: String,
    toplevel_xid: u32,
    reason: String,
    flags: u32,
}

/// Stands in for GNOME's session manager, telling the test each inhibitor and its caller's name.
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
    ) -> u32 {
        let caller = header
            .sender()
            .map_or_else(String::new, ToString::to_string);
        let _ = self.calls.send((
            SessionInhibitCall {
                app_id,
                toplevel_xid,
                reason,
                flags,
            },
            caller,
        ));
        1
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

#[tokio::test]
async fn on_gnome_the_hold_is_a_session_inhibitor_of_suspend_alone_that_goes_with_the_hold()
-> anyhow::Result<()> {
    let (_system_daemon, system) = start_bus()?;
    let (_logind, mut logind_calls) = serve_logind(&system).await?;
    let (_session_daemon, session) = start_bus()?;
    let (calls, mut received) = mpsc::unbounded_channel();
    let _session_manager = zbus::connection::Builder::address(session.as_str())?
        .name("org.gnome.SessionManager")?
        .serve_at("/org/gnome/SessionManager", FakeSessionManager { calls })?
        .build()
        .await?;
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
    let gone = tokio::time::timeout(WAIT_MAX, async {
        while has_owner(&watcher, &caller).await? {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        anyhow::Ok(())
    })
    .await;
    assert!(
        matches!(gone, Ok(Ok(()))),
        "the connection that holds GNOME's inhibitor outlived the hold"
    );
    Ok(())
}

#[tokio::test]
async fn without_gnome_the_hold_is_a_logind_sleep_block_until_it_drops() -> anyhow::Result<()> {
    let (_system_daemon, system) = start_bus()?;
    let (_logind, mut logind_calls) = serve_logind(&system).await?;
    let (_session_daemon, session) = start_bus()?;
    let inhibitor = DesktopIdleSuspendInhibitor::at_addresses(system, Some(session), None);

    let hold = inhibitor.inhibit().await?;
    let (call, mut reader) = logind_calls.recv().await.context("logind saw no call")?;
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
    let read = tokio::task::spawn_blocking(move || reader.read(&mut [0; 1]));
    let read = tokio::time::timeout(WAIT_MAX, read)
        .await
        .context("the inhibitor file stayed open after the hold dropped")???;
    assert_eq!(read, 0);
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

    assert_eq!(inhibitor.idle_suspend_delay().await, None);
    Ok(())
}
