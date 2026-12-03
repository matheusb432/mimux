//! Follows logind's word that this machine is about to sleep or shut down, holding a `delay`
//! inhibitor so logind waits while the server tells the other boxes, and tells why it sleeps: its
//! lid, and on GNOME how long nobody used its own keyboard. logind drops the inhibitor once its
//! file closes, so a lost connection or a crashed server holds nothing.

use std::{collections::HashMap, time::Duration};

use anyhow::Context as _;
use futures_util::StreamExt as _;
use mimux_application::ports::{PowerEvent, PowerEventSource, PowerEvents, PowerEventsError};
use mimux_models::{RemoteHostPowerDown, RemoteHostShutdownKind, RemoteHostSleepReason};
use zbus::zvariant::{OwnedFd, OwnedValue};

use crate::logind_sleep_inhibitor::LogindBus;

const LOGIND_NAME: &str = "org.freedesktop.login1";
const LOGIND_PATH: &str = "/org/freedesktop/login1";
const LOGIND_MANAGER: &str = "org.freedesktop.login1.Manager";
const IDLE_MONITOR_NAME: &str = "org.gnome.Mutter.IdleMonitor";
const IDLE_MONITOR_PATH: &str = "/org/gnome/Mutter/IdleMonitor/Core";
/// What `systemd-inhibit --list` shows for this server's delay inhibitor.
const INHIBITOR_WHO: &str = "mimux";
const INHIBITOR_WHY: &str = "telling the other boxes";
/// Bounds learning why the machine goes down, which runs while logind waits.
const DOWN_PROBE_DURATION_MAX: Duration = Duration::from_millis(250);
/// Bounds connecting to the session bus that GNOME's idle monitor is on.
const SESSION_BUS_CONNECT_TIMEOUT: Duration = Duration::from_secs(2);
/// Bounds each `gsettings` read of GNOME's idle suspend.
const GSETTINGS_READ_TIMEOUT: Duration = Duration::from_secs(1);
/// GNOME suspends once nobody used the keyboard for its timeout; a sleep at least this close to
/// it counts as GNOME's.
const IDLE_SLEEP_MARGIN: Duration = Duration::from_mins(1);
/// Bounds logind's signals waiting to be read.
const SIGNALS_QUEUED_MAX: usize = 16;
/// Spaces the attempts at a delay inhibitor logind refused, so a refusal after a wake does not
/// leave the next sleep unannounced.
const INHIBITOR_RETRY_DELAY_MIN: Duration = Duration::from_secs(1);
const INHIBITOR_RETRY_DELAY_MAX: Duration = Duration::from_mins(5);

/// When this machine's desktop suspends it after nobody uses its keyboard.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum IdleSleep {
    Never,
    After(Duration),
    /// The desktop's setting could not be read, as on a desktop other than GNOME.
    Unknown,
}

/// The user's session bus, which GNOME's idle monitor, power daemon, and session manager are on.
#[derive(Clone)]
pub(crate) enum SessionBus {
    /// The bus `DBUS_SESSION_BUS_ADDRESS` names.
    Environment,
    Address(String),
    None,
}

impl SessionBus {
    /// Connects within [`SESSION_BUS_CONNECT_TIMEOUT`], with `method_timeout` bounding each call on
    /// the connection; `None` without a session bus.
    pub(crate) async fn connect(&self, method_timeout: Duration) -> Option<zbus::Connection> {
        let builder = match self {
            Self::Environment => zbus::connection::Builder::session(),
            Self::Address(address) => zbus::connection::Builder::address(address.as_str()),
            Self::None => return None,
        }
        .ok()?;
        tokio::time::timeout(
            SESSION_BUS_CONNECT_TIMEOUT,
            builder.method_timeout(method_timeout).build(),
        )
        .await
        .ok()?
        .ok()
    }
}

#[derive(Clone, Copy)]
enum IdleSleepSetting {
    /// Read through `gsettings` from GNOME's power settings, again after each wake.
    Gnome,
    Fixed(IdleSleep),
}

/// Reaches logind and, for why the machine sleeps, GNOME's idle monitor.
pub struct LogindPowerEventSource {
    system: LogindBus,
    session: SessionBus,
    idle_sleep: IdleSleepSetting,
}

impl LogindPowerEventSource {
    /// Reaches logind on the system bus, or the bus `DBUS_SYSTEM_BUS_ADDRESS` names, and the idle
    /// monitor on the user's session bus, reading GNOME's idle suspend through `gsettings`.
    #[must_use]
    pub const fn system() -> Self {
        Self {
            system: LogindBus::System,
            session: SessionBus::Environment,
            idle_sleep: IdleSleepSetting::Gnome,
        }
    }

    /// Reaches logind on the bus at `system` and the idle monitor on the bus at `session`, such
    /// as a test's private buses, with `idle_sleep` as the desktop's idle suspend.
    #[must_use]
    pub fn at_addresses(system: String, session: Option<String>, idle_sleep: IdleSleep) -> Self {
        Self {
            system: LogindBus::Address(system),
            session: match session {
                Some(session) => SessionBus::Address(session),
                None => SessionBus::None,
            },
            idle_sleep: IdleSleepSetting::Fixed(idle_sleep),
        }
    }
}

impl PowerEventSource for LogindPowerEventSource {
    type Events = LogindPowerEvents;

    async fn open(&self) -> Result<LogindPowerEvents, PowerEventsError> {
        self.open_events().await.map_err(PowerEventsError)
    }
}

impl LogindPowerEventSource {
    async fn open_events(&self) -> anyhow::Result<LogindPowerEvents> {
        let system = self.system.connect().await?;
        let rule = zbus::MatchRule::builder()
            .msg_type(zbus::message::Type::Signal)
            .sender(LOGIND_NAME)?
            .path(LOGIND_PATH)?
            .interface(LOGIND_MANAGER)?
            .build();
        // Subscribing before the inhibitor exists leaves no moment it holds the machine unheard.
        let signals = zbus::MessageStream::for_match_rule(rule, &system, Some(SIGNALS_QUEUED_MAX))
            .await
            .context("following logind's signals")?;
        let wait_max = manager_property::<u64>(&system, "InhibitDelayMaxUSec")
            .await
            .ok()
            .map(Duration::from_micros);
        let session = self.session.connect(DOWN_PROBE_DURATION_MAX).await;
        let mut events = LogindPowerEvents {
            system,
            signals,
            inhibitor: None,
            wants_inhibitor: true,
            inhibitor_retry: None,
            wait_max,
            session,
            idle_sleep_setting: self.idle_sleep,
            idle_sleep: IdleSleep::Unknown,
            reads_idle_sleep: true,
        };
        events.prepare().await;
        Ok(events)
    }
}

/// Lets the machine go down once dropped, by closing logind's inhibitor file.
pub struct LogindPowerHold {
    _file: Option<OwnedFd>,
}

/// One connection to logind, with the delay inhibitor it holds while the machine is up.
pub struct LogindPowerEvents {
    system: zbus::Connection,
    signals: zbus::MessageStream,
    inhibitor: Option<OwnedFd>,
    /// Whether the inhibitor is to be taken before the next signal, as once the machine is up.
    wants_inhibitor: bool,
    /// When to ask again for the inhibitor logind refused, and the wait after that.
    inhibitor_retry: Option<InhibitorRetry>,
    wait_max: Option<Duration>,
    session: Option<zbus::Connection>,
    idle_sleep_setting: IdleSleepSetting,
    idle_sleep: IdleSleep,
    reads_idle_sleep: bool,
}

impl PowerEvents for LogindPowerEvents {
    type Hold = LogindPowerHold;

    async fn next_event(&mut self) -> Result<PowerEvent<LogindPowerHold>, PowerEventsError> {
        match self.next_power_event().await {
            Ok(event) => Ok(event),
            Err(error) => {
                // A connection that no longer hears logind must not keep it waiting.
                self.inhibitor = None;
                Err(PowerEventsError(error))
            }
        }
    }
}

impl LogindPowerEvents {
    /// Takes the inhibitor and reads the desktop's idle suspend when either is due, as after the
    /// machine came back up.
    async fn prepare(&mut self) {
        if self.wants_inhibitor {
            self.wants_inhibitor = false;
            self.inhibitor_retry = None;
            self.take_inhibitor().await;
        }
        if self.reads_idle_sleep {
            self.reads_idle_sleep = false;
            self.idle_sleep = match self.idle_sleep_setting {
                IdleSleepSetting::Gnome => read_gnome_idle_sleep().await,
                IdleSleepSetting::Fixed(idle_sleep) => idle_sleep,
            };
        }
    }

    /// Takes the delay inhibitor, or schedules the next attempt when logind refuses it.
    async fn take_inhibitor(&mut self) {
        match take_delay_inhibitor(&self.system).await {
            Ok(file) => {
                self.inhibitor = Some(file);
                if self.inhibitor_retry.take().is_some() {
                    tracing::info!("logind gave the delay inhibitor it refused before");
                }
            }
            Err(error) => {
                let retry = InhibitorRetry::after(self.inhibitor_retry);
                if self.inhibitor_retry.is_none() {
                    tracing::warn!(
                        error = format!("{error:#}"),
                        "logind gave no delay inhibitor, so the other boxes may not hear this \
                         machine go to sleep; asking again"
                    );
                }
                self.inhibitor_retry = Some(retry);
            }
        }
    }

    async fn next_power_event(&mut self) -> anyhow::Result<PowerEvent<LogindPowerHold>> {
        self.prepare().await;
        loop {
            let retry_at = self.inhibitor_retry.map(|retry| retry.at);
            let message = tokio::select! {
                message = self.signals.next() => message,
                () = sleep_until_some(retry_at) => {
                    self.take_inhibitor().await;
                    continue;
                }
            };
            let message = message
                .context("logind's bus closed")?
                .context("reading logind's signals")?;
            let signaled_at = tokio::time::Instant::now();
            let header = message.header();
            let Some(member) = header.member() else {
                continue;
            };
            let sleeping = match member.as_str() {
                "PrepareForSleep" => true,
                "PrepareForShutdown" => false,
                _ => continue,
            };
            let starting: bool = message
                .body()
                .deserialize()
                .context("reading logind's signal")?;
            if !starting {
                self.wants_inhibitor = true;
                self.inhibitor_retry = None;
                self.reads_idle_sleep = true;
                return Ok(PowerEvent::Woke);
            }
            let down = if sleeping {
                RemoteHostPowerDown::Sleep(self.sleep_reason().await)
            } else {
                RemoteHostPowerDown::Shutdown(self.shutdown_kind().await)
            };
            self.inhibitor_retry = None;
            return Ok(PowerEvent::GoingDown {
                down,
                hold: LogindPowerHold {
                    _file: self.inhibitor.take(),
                },
                wait_max: self.wait_max,
                signaled_at,
            });
        }
    }

    async fn sleep_reason(&self) -> RemoteHostSleepReason {
        let lid = async {
            manager_property::<bool>(&self.system, "LidClosed")
                .await
                .ok()
        };
        let idle = async {
            let session = self.session.as_ref()?;
            let reply = session
                .call_method(
                    Some(IDLE_MONITOR_NAME),
                    IDLE_MONITOR_PATH,
                    Some(IDLE_MONITOR_NAME),
                    "GetIdletime",
                    &(),
                )
                .await
                .ok()?;
            reply
                .body()
                .deserialize::<u64>()
                .ok()
                .map(Duration::from_millis)
        };
        let probed =
            tokio::time::timeout(DOWN_PROBE_DURATION_MAX, async { tokio::join!(lid, idle) }).await;
        let (lid_closed, idle) = probed.unwrap_or((None, None));
        sleep_reason(lid_closed, idle, self.idle_sleep)
    }

    async fn shutdown_kind(&self) -> RemoteHostShutdownKind {
        let metadata = tokio::time::timeout(
            DOWN_PROBE_DURATION_MAX,
            manager_property::<HashMap<String, OwnedValue>>(
                &self.system,
                "PreparingForShutdownWithMetadata",
            ),
        )
        .await;
        let shutdown_type = metadata
            .ok()
            .and_then(Result::ok)
            .and_then(|metadata| metadata.get("type").cloned())
            .and_then(|value| String::try_from(value).ok());
        shutdown_kind(shutdown_type.as_deref())
    }
}

/// The next attempt at a refused delay inhibitor: when, and the wait it follows, which doubles from
/// [`INHIBITOR_RETRY_DELAY_MIN`] to [`INHIBITOR_RETRY_DELAY_MAX`].
#[derive(Clone, Copy)]
struct InhibitorRetry {
    at: tokio::time::Instant,
    delay: Duration,
}

impl InhibitorRetry {
    fn after(previous: Option<Self>) -> Self {
        let delay = previous.map_or(INHIBITOR_RETRY_DELAY_MIN, |previous| {
            (previous.delay * 2).min(INHIBITOR_RETRY_DELAY_MAX)
        });
        Self {
            at: tokio::time::Instant::now() + delay,
            delay,
        }
    }
}

/// Resolves at `at`, or never without one.
async fn sleep_until_some(at: Option<tokio::time::Instant>) {
    match at {
        Some(at) => tokio::time::sleep_until(at).await,
        None => std::future::pending().await,
    }
}

async fn take_delay_inhibitor(system: &zbus::Connection) -> anyhow::Result<OwnedFd> {
    let reply = system
        .call_method(
            Some(LOGIND_NAME),
            LOGIND_PATH,
            Some(LOGIND_MANAGER),
            "Inhibit",
            &("sleep:shutdown", INHIBITOR_WHO, INHIBITOR_WHY, "delay"),
        )
        .await
        .context("asking logind for a delay inhibitor")?;
    reply
        .body()
        .deserialize::<OwnedFd>()
        .context("reading logind's inhibitor file")
}

async fn manager_property<T>(system: &zbus::Connection, name: &str) -> anyhow::Result<T>
where
    T: TryFrom<OwnedValue>,
    T::Error: Into<zbus::zvariant::Error>,
{
    let reply = system
        .call_method(
            Some(LOGIND_NAME),
            LOGIND_PATH,
            Some("org.freedesktop.DBus.Properties"),
            "Get",
            &(LOGIND_MANAGER, name),
        )
        .await
        .with_context(|| format!("reading logind's {name}"))?;
    let value: OwnedValue = reply
        .body()
        .deserialize()
        .with_context(|| format!("reading logind's {name}"))?;
    T::try_from(value)
        .map_err(Into::into)
        .with_context(|| format!("reading logind's {name}"))
}

/// Why the machine sleeps: its lid closed, or GNOME suspended it after nobody used its keyboard
/// for about its idle timeout, or else someone asked; unknown when neither can be read.
fn sleep_reason(
    lid_closed: Option<bool>,
    idle: Option<Duration>,
    idle_sleep: IdleSleep,
) -> RemoteHostSleepReason {
    if lid_closed == Some(true) {
        return RemoteHostSleepReason::LidClosed;
    }
    match (idle, idle_sleep) {
        (Some(idle), IdleSleep::After(after)) if idle + IDLE_SLEEP_MARGIN >= after => {
            RemoteHostSleepReason::Idle
        }
        (Some(_), IdleSleep::After(_) | IdleSleep::Never) => RemoteHostSleepReason::Requested,
        (None, _) | (Some(_), IdleSleep::Unknown) => RemoteHostSleepReason::Unknown,
    }
}

/// What a shutdown ends in, from the `type` logind's metadata names.
fn shutdown_kind(shutdown_type: Option<&str>) -> RemoteHostShutdownKind {
    match shutdown_type {
        Some("poweroff" | "power-off" | "halt") => RemoteHostShutdownKind::PowerOff,
        Some("reboot" | "soft-reboot" | "kexec") => RemoteHostShutdownKind::Reboot,
        Some(_) | None => RemoteHostShutdownKind::Unknown,
    }
}

const GNOME_POWER_SCHEMA: &str = "org.gnome.settings-daemon.plugins.power";

/// GNOME's idle suspend: the shortest timeout of a power source whose idle action suspends or
/// hibernates, or never when none does.
async fn read_gnome_idle_sleep() -> IdleSleep {
    let (ac_type, ac_timeout, battery_type, battery_timeout) = tokio::join!(
        read_gsetting("sleep-inactive-ac-type"),
        read_gsetting("sleep-inactive-ac-timeout"),
        read_gsetting("sleep-inactive-battery-type"),
        read_gsetting("sleep-inactive-battery-timeout"),
    );
    idle_sleep_from_settings([(ac_type, ac_timeout), (battery_type, battery_timeout)])
}

pub(crate) async fn read_gsetting(key: &str) -> Option<String> {
    let mut command = tokio::process::Command::new("gsettings");
    command
        .args(["get", GNOME_POWER_SCHEMA, key])
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true);
    let output = tokio::time::timeout(GSETTINGS_READ_TIMEOUT, command.output())
        .await
        .ok()?
        .ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

/// What GNOME does once one power source's idle timeout passes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum GnomeIdleAction {
    SleepsAfter(Duration),
    StaysAwake,
    Unreadable,
}

/// What GNOME does after a power source's idle timeout, from its `gsettings` action and timeout
/// as `gsettings get` prints them, such as `'suspend'` and `3600` or `int32 3600`.
pub(crate) fn gnome_idle_action(action: Option<&str>, timeout: Option<&str>) -> GnomeIdleAction {
    let (Some(action), Some(timeout)) = (action, timeout) else {
        return GnomeIdleAction::Unreadable;
    };
    let Some(seconds) = timeout
        .rsplit(' ')
        .next()
        .and_then(|seconds| seconds.parse::<u64>().ok())
    else {
        return GnomeIdleAction::Unreadable;
    };
    let sleeps = matches!(action.trim_matches('\''), "suspend" | "hibernate");
    if sleeps && seconds > 0 {
        GnomeIdleAction::SleepsAfter(Duration::from_secs(seconds))
    } else {
        GnomeIdleAction::StaysAwake
    }
}

/// The idle suspend from each power source's `gsettings` action and timeout.
fn idle_sleep_from_settings(sources: [(Option<String>, Option<String>); 2]) -> IdleSleep {
    let mut shortest: Option<Duration> = None;
    for (action, timeout) in sources {
        match gnome_idle_action(action.as_deref(), timeout.as_deref()) {
            GnomeIdleAction::Unreadable => return IdleSleep::Unknown,
            GnomeIdleAction::StaysAwake => {}
            GnomeIdleAction::SleepsAfter(after) => {
                shortest = Some(shortest.map_or(after, |shortest| shortest.min(after)));
            }
        }
    }
    shortest.map_or(IdleSleep::Never, IdleSleep::After)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_closed_lid_or_a_sleep_at_gnomes_idle_timeout_names_the_reason() {
        let hour = Duration::from_hours(1);
        let after_an_hour = IdleSleep::After(hour);
        assert_eq!(
            sleep_reason(Some(true), Some(hour), after_an_hour),
            RemoteHostSleepReason::LidClosed
        );
        assert_eq!(
            sleep_reason(Some(false), Some(hour), after_an_hour),
            RemoteHostSleepReason::Idle
        );
        assert_eq!(
            sleep_reason(
                None,
                hour.checked_sub(Duration::from_secs(59)),
                after_an_hour
            ),
            RemoteHostSleepReason::Idle,
            "the idle monitor may read a little early"
        );
        assert_eq!(
            sleep_reason(Some(false), Some(Duration::from_secs(3)), after_an_hour),
            RemoteHostSleepReason::Requested
        );
        assert_eq!(
            sleep_reason(Some(false), Some(hour * 5), IdleSleep::Never),
            RemoteHostSleepReason::Requested,
            "a desktop that never idle-suspends was asked to"
        );
        assert_eq!(
            sleep_reason(Some(false), None, after_an_hour),
            RemoteHostSleepReason::Unknown
        );
        assert_eq!(
            sleep_reason(Some(false), Some(hour), IdleSleep::Unknown),
            RemoteHostSleepReason::Unknown
        );
        assert_eq!(
            sleep_reason(None, None, IdleSleep::Unknown),
            RemoteHostSleepReason::Unknown
        );
    }

    #[test]
    fn gnomes_idle_suspend_is_its_shortest_timeout_that_sleeps() {
        let setting =
            |action: &str, timeout: &str| (Some(format!("'{action}'")), Some(timeout.to_owned()));
        assert_eq!(
            idle_sleep_from_settings([setting("suspend", "3600"), setting("nothing", "900")]),
            IdleSleep::After(Duration::from_hours(1))
        );
        assert_eq!(
            idle_sleep_from_settings([
                setting("suspend", "int32 3600"),
                setting("hibernate", "1200")
            ]),
            IdleSleep::After(Duration::from_mins(20))
        );
        assert_eq!(
            idle_sleep_from_settings([setting("nothing", "3600"), setting("suspend", "0")]),
            IdleSleep::Never
        );
        assert_eq!(
            idle_sleep_from_settings([(None, None), setting("suspend", "900")]),
            IdleSleep::Unknown,
            "without gsettings, nothing says when GNOME suspends"
        );
        assert_eq!(
            idle_sleep_from_settings([setting("suspend", "soon"), setting("suspend", "900")]),
            IdleSleep::Unknown
        );
    }

    #[test]
    fn loginds_shutdown_type_names_a_power_off_or_a_reboot() {
        for (shutdown_type, kind) in [
            (Some("poweroff"), RemoteHostShutdownKind::PowerOff),
            (Some("halt"), RemoteHostShutdownKind::PowerOff),
            (Some("reboot"), RemoteHostShutdownKind::Reboot),
            (Some("soft-reboot"), RemoteHostShutdownKind::Reboot),
            (Some("kexec"), RemoteHostShutdownKind::Reboot),
            (Some("something-new"), RemoteHostShutdownKind::Unknown),
            (None, RemoteHostShutdownKind::Unknown),
        ] {
            assert_eq!(shutdown_kind(shutdown_type), kind, "{shutdown_type:?}");
        }
    }
}
