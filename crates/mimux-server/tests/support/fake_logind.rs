//! A stand-in logind on a private bus, and a stand-in GNOME idle monitor or session on another,
//! whose sockets are paths, so a server in a network lab box reaches them as well as one beside
//! the test.

use std::{
    io::{BufRead as _, BufReader, PipeReader, Read as _},
    path::Path,
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

use tokio::sync::mpsc;
use zbus::object_server::SignalEmitter;

const LOGIND_PATH: &str = "/org/freedesktop/login1";
const CALL_WAIT_MAX: Duration = Duration::from_secs(10);

/// A `dbus-daemon` listening at a path, stopped once dropped.
pub struct BusDaemon {
    child: Child,
    address: String,
}

impl BusDaemon {
    pub fn start(directory: &Path) -> Self {
        std::fs::create_dir_all(directory).unwrap();
        let configuration = directory.join("bus.conf");
        std::fs::write(
            &configuration,
            format!(
                r#"<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN"
 "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig>
  <type>custom</type>
  <listen>unix:path={}</listen>
  <auth>EXTERNAL</auth>
  <policy context="default">
    <allow user="*"/>
    <allow own="*"/>
    <allow send_destination="*" eavesdrop="true"/>
    <allow eavesdrop="true"/>
  </policy>
</busconfig>
"#,
                directory.join("bus").display()
            ),
        )
        .unwrap();
        let mut child = Command::new("dbus-daemon")
            .arg(format!("--config-file={}", configuration.display()))
            .args(["--nofork", "--print-address=1"])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let mut address = String::new();
        BufReader::new(child.stdout.take().unwrap())
            .read_line(&mut address)
            .unwrap();
        Self {
            child,
            address: address.trim().to_owned(),
        }
    }

    pub fn address(&self) -> &str {
        &self.address
    }
}

impl Drop for BusDaemon {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// An inhibitor a server took: what it asked for and the read end of the file logind handed it.
pub struct Inhibitor {
    pub what: String,
    pub who: String,
    pub why: String,
    pub mode: String,
    file: PipeReader,
}

impl Inhibitor {
    /// Waits until nothing holds the inhibitor, returning how long that took.
    pub async fn released(self) -> Duration {
        let started = Instant::now();
        let mut file = self.file;
        let read = tokio::task::spawn_blocking(move || file.read(&mut [0; 1]));
        let read = tokio::time::timeout(CALL_WAIT_MAX, read).await;
        assert!(read.is_ok(), "the server kept its inhibitor");
        let read = read.unwrap().unwrap().unwrap();
        assert_eq!(read, 0, "the inhibitor file carried data");
        started.elapsed()
    }
}

struct Manager {
    inhibitors: mpsc::UnboundedSender<Inhibitor>,
    lid_closed: bool,
    delay_max: Duration,
}

#[zbus::interface(name = "org.freedesktop.login1.Manager")]
impl Manager {
    fn inhibit(
        &self,
        what: String,
        who: String,
        why: String,
        mode: String,
    ) -> zbus::fdo::Result<zbus::zvariant::OwnedFd> {
        let (reader, writer) =
            std::io::pipe().map_err(|error| zbus::fdo::Error::Failed(error.to_string()))?;
        self.inhibitors
            .send(Inhibitor {
                what,
                who,
                why,
                mode,
                file: reader,
            })
            .map_err(|error| zbus::fdo::Error::Failed(error.to_string()))?;
        Ok(std::os::fd::OwnedFd::from(writer).into())
    }

    #[zbus(property)]
    fn lid_closed(&self) -> bool {
        self.lid_closed
    }

    #[zbus(property, name = "InhibitDelayMaxUSec")]
    fn inhibit_delay_max(&self) -> u64 {
        u64::try_from(self.delay_max.as_micros()).unwrap_or(u64::MAX)
    }

    #[zbus(signal)]
    async fn prepare_for_sleep(emitter: &SignalEmitter<'_>, start: bool) -> zbus::Result<()>;
}

/// Stands in for logind's manager on a bus of its own.
pub struct FakeLogind {
    connection: zbus::Connection,
    inhibitors: mpsc::UnboundedReceiver<Inhibitor>,
    bus: BusDaemon,
}

impl FakeLogind {
    pub async fn start(directory: &Path) -> Self {
        let bus = BusDaemon::start(directory);
        let (inhibitors, received) = mpsc::unbounded_channel();
        let connection = zbus::connection::Builder::address(bus.address())
            .unwrap()
            .name("org.freedesktop.login1")
            .unwrap()
            .serve_at(
                LOGIND_PATH,
                Manager {
                    inhibitors,
                    lid_closed: false,
                    delay_max: Duration::from_secs(5),
                },
            )
            .unwrap()
            .build()
            .await
            .unwrap();
        Self {
            connection,
            inhibitors: received,
            bus,
        }
    }

    /// The address a server's `DBUS_SYSTEM_BUS_ADDRESS` names to reach this logind.
    pub fn address(&self) -> &str {
        self.bus.address()
    }

    /// The next `delay` inhibitor a server took, skipping the `block` ones its agents take.
    pub async fn delay_inhibitor(&mut self) -> Inhibitor {
        let inhibitor =
            tokio::time::timeout(CALL_WAIT_MAX, next_delay_inhibitor(&mut self.inhibitors)).await;
        assert!(inhibitor.is_ok(), "no server took a delay inhibitor");
        inhibitor.unwrap()
    }

    /// Says the machine is about to sleep, or has resumed.
    pub async fn prepare_for_sleep(&self, start: bool) {
        let manager = self
            .connection
            .object_server()
            .interface::<_, Manager>(LOGIND_PATH)
            .await
            .unwrap();
        Manager::prepare_for_sleep(manager.signal_emitter(), start)
            .await
            .unwrap();
    }
}

/// The next `delay` inhibitor among `inhibitors`, skipping the `block` ones agents take.
async fn next_delay_inhibitor(inhibitors: &mut mpsc::UnboundedReceiver<Inhibitor>) -> Inhibitor {
    loop {
        let inhibitor = inhibitors.recv().await.unwrap();
        if inhibitor.mode == "delay" {
            return inhibitor;
        }
    }
}

struct IdleMonitor {
    idle: Duration,
}

#[zbus::interface(name = "org.gnome.Mutter.IdleMonitor")]
impl IdleMonitor {
    fn get_idletime(&self) -> u64 {
        u64::try_from(self.idle.as_millis()).unwrap()
    }
}

/// Stands in for GNOME's idle monitor on a session bus of its own, reporting `idle` without input.
pub struct FakeIdleMonitor {
    _connection: zbus::Connection,
    bus: BusDaemon,
}

impl FakeIdleMonitor {
    pub async fn start(directory: &Path, idle: Duration) -> Self {
        let bus = BusDaemon::start(directory);
        let connection = zbus::connection::Builder::address(bus.address())
            .unwrap()
            .name("org.gnome.Mutter.IdleMonitor")
            .unwrap()
            .serve_at("/org/gnome/Mutter/IdleMonitor/Core", IdleMonitor { idle })
            .unwrap()
            .build()
            .await
            .unwrap();
        Self {
            _connection: connection,
            bus,
        }
    }

    /// The address a server's `DBUS_SESSION_BUS_ADDRESS` names to reach this monitor.
    pub fn address(&self) -> &str {
        self.bus.address()
    }
}

/// An inhibitor a server asked GNOME's session manager for.
pub struct SessionInhibitor {
    pub app_id: String,
    pub toplevel_xid: u32,
    pub reason: String,
    pub flags: u32,
    /// The caller's unique name on the session bus, which the session manager drops the inhibitor
    /// with.
    caller: String,
}

struct SessionManager {
    inhibitors: mpsc::UnboundedSender<SessionInhibitor>,
}

#[zbus::interface(name = "org.gnome.SessionManager")]
impl SessionManager {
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
        let _ = self.inhibitors.send(SessionInhibitor {
            app_id,
            toplevel_xid,
            reason,
            flags,
            caller: header
                .sender()
                .map_or_else(String::new, ToString::to_string),
        });
        1
    }
}

/// Stands in for a GNOME session on a session bus of its own: its session manager, which records
/// inhibitors, and its power daemon's name, which says GNOME idle-suspends the machine.
pub struct FakeGnomeSession {
    connection: zbus::Connection,
    inhibitors: mpsc::UnboundedReceiver<SessionInhibitor>,
    bus: BusDaemon,
}

impl FakeGnomeSession {
    pub async fn start(directory: &Path) -> Self {
        let bus = BusDaemon::start(directory);
        let (inhibitors, received) = mpsc::unbounded_channel();
        let connection = zbus::connection::Builder::address(bus.address())
            .unwrap()
            .name("org.gnome.SessionManager")
            .unwrap()
            .name("org.gnome.SettingsDaemon.Power")
            .unwrap()
            .serve_at("/org/gnome/SessionManager", SessionManager { inhibitors })
            .unwrap()
            .build()
            .await
            .unwrap();
        Self {
            connection,
            inhibitors: received,
            bus,
        }
    }

    /// The address a server's `DBUS_SESSION_BUS_ADDRESS` names to reach this session.
    pub fn address(&self) -> &str {
        self.bus.address()
    }

    /// The next inhibitor a server asked for.
    pub async fn inhibitor(&mut self) -> SessionInhibitor {
        let inhibitor = tokio::time::timeout(CALL_WAIT_MAX, self.inhibitors.recv()).await;
        assert!(inhibitor.is_ok(), "no server asked GNOME for an inhibitor");
        inhibitor.unwrap().unwrap()
    }

    /// Waits until the connection that asked for `inhibitor` closes, which has GNOME drop it,
    /// returning how long that took.
    pub async fn released(&self, inhibitor: &SessionInhibitor) -> Duration {
        let started = Instant::now();
        let released = tokio::time::timeout(CALL_WAIT_MAX, async {
            while self.has_owner(&inhibitor.caller).await {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await;
        assert!(released.is_ok(), "the server kept GNOME's inhibitor");
        started.elapsed()
    }

    async fn has_owner(&self, name: &str) -> bool {
        self.connection
            .call_method(
                Some("org.freedesktop.DBus"),
                "/org/freedesktop/DBus",
                Some("org.freedesktop.DBus"),
                "NameHasOwner",
                &name,
            )
            .await
            .unwrap()
            .body()
            .deserialize()
            .unwrap()
    }
}

/// A `gsettings` that reports GNOME suspending after `after_seconds` without input, on the charger
/// and on battery.
pub fn gsettings_idle_suspend(after_seconds: u64) -> String {
    format!(
        "#!/bin/sh
case \"$3\" in
  sleep-inactive-*-type) echo \"'suspend'\" ;;
  \
         sleep-inactive-*-timeout) echo {after_seconds} ;;
  *) exit 1 ;;
esac
"
    )
}
