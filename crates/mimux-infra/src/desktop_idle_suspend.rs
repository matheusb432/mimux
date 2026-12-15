//! Holds this machine's desktop off idle-suspending it, for while one of its terminals is in use
//! from another device or its agents work.
//!
//! GNOME's power daemon leaves its sleep timer unarmed while a session inhibitor that names
//! suspend is held, and arms it again once none is, counted on the compositor's idle time, which
//! restarts whenever the session's inhibitors change, so the machine suspends its whole delay
//! after the hold ends. While such an inhibitor is held, the session manager holds a `block-weak`
//! logind `sleep` inhibitor of its own, which logind does not enforce against the user's own
//! requests or privileged ones. A logind `sleep` block would instead have GNOME give up the
//! suspend it tries during the hold until the next stretch without that input, so the hold for
//! working agents, which blocks every suspend through logind, takes the session inhibitor beside
//! its block, and takes it again from a session manager that starts or replaces another during
//! the hold, as at a login. hypridle's own inhibitors stop its screen blanking too, so a hypridle
//! desktop is held through that block. A hypridle listener whose `condition_cmd` fails asks it
//! again every `condition_retry` seconds, and runs its suspend command once it succeeds; a suspend
//! logind refuses waits for another of the listener's timeouts.
//!
//! While the login screen is in front on `seat0`, a service that suspends the machine once the
//! login screen has sat idle, with no sleep block held, for the desktop's idle-suspend delay,
//! checks about once a minute and counts from the last check that found a block. A terminal there
//! holds a `block-weak` logind `sleep` inhibitor for a few of those checks after its last input,
//! which the service counts and logind does not enforce against GNOME's own suspend after someone
//! logs in. The delay is read from GNOME's power settings, which that service's delay follows.

use std::{
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use anyhow::Context as _;
use mimux_application::ports::{IdleSuspendInhibitor, SleepInhibitor, SleepInhibitorError};
use mimux_models::{
    agents::AgentsWorking,
    sleep_hold::{IdleSuspend, IdleSuspendCountStart, IdleSuspendDelay},
    system_settings::PowerSource,
};
use zbus::zvariant::OwnedValue;

use crate::{
    logind_power_events::{GnomeIdleAction, SessionBus, gnome_idle_action, read_gsetting},
    logind_seat::active_session_properties,
    logind_sleep_inhibitor::{
        LOGIND_CALL_TIMEOUT, LogindBlockMode, LogindBus, LogindSleepHold, LogindSleepInhibitor,
    },
};

/// The name GNOME's power daemon, which idle-suspends the machine, holds on the session bus.
const GNOME_POWER_NAME: &str = "org.gnome.SettingsDaemon.Power";
const SESSION_MANAGER_NAME: &str = "org.gnome.SessionManager";
const SESSION_MANAGER_PATH: &str = "/org/gnome/SessionManager";
/// The session manager's flag that inhibits suspending, apart from idleness and logging out.
const SESSION_INHIBIT_SUSPEND: u32 = 4;
const SESSION_INHIBITOR_APP_ID: &str = "mimux";
/// What GNOME and `systemd-inhibit --list` show for the hold of a terminal in use.
const INHIBITOR_WHY: &str = "a terminal on this computer is in use";
const UPOWER_NAME: &str = "org.freedesktop.UPower";
const UPOWER_PATH: &str = "/org/freedesktop/UPower";
/// Bounds each call on the session bus.
const SESSION_CALL_TIMEOUT: Duration = Duration::from_secs(2);
/// Spaces the checks that GNOME's session manager still holds the inhibitor for working agents.
/// A session manager starts, or replaces another, at a login, whose input GNOME counts its whole
/// idle-suspend delay from, so a check sooner than that delay takes the inhibitor in time.
const GNOME_INHIBITOR_CHECK_INTERVAL: Duration = Duration::from_mins(1);
/// Bounds the processes looked through for hypridle.
const PROCESSES_SCANNED_MAX: usize = 65_536;
/// Bounds the hypridle configuration read.
const HYPRIDLE_CONFIG_BYTES_MAX: u64 = 1024 * 1024;
/// What logind classes the login screen's session as.
const LOGIN_SCREEN_SESSION_CLASS: &str = "greeter";
/// Spaces the checks of a service that suspends the machine while its login screen sits idle.
const LOGIN_SCREEN_SUSPEND_CHECK_INTERVAL: Duration = Duration::from_mins(1);

/// Reads and holds off the idle suspend of the login screen, when it is in front, of GNOME, when
/// its power daemon runs on the session bus, or of hypridle, when it runs, and blocks the machine's
/// sleep while its agents work.
pub struct DesktopIdleSuspendInhibitor {
    session: SessionBus,
    system: LogindBus,
    logind: LogindSleepInhibitor,
    hypridle_config: Option<PathBuf>,
    gnome_inhibitor_check_interval: Duration,
    /// Whether working agents were last found holding sleep off without GNOME's inhibitor on a
    /// machine whose session manager is known, which is reported once.
    gnome_inhibitor_missing: Arc<AtomicBool>,
}

impl DesktopIdleSuspendInhibitor {
    /// Reaches GNOME on the user's session bus and logind and `UPower` on the system bus, or
    /// the buses `DBUS_SESSION_BUS_ADDRESS` and `DBUS_SYSTEM_BUS_ADDRESS` name, and reads
    /// hypridle's configuration from `hypr/hypridle.conf` in the user's configuration directory.
    #[must_use]
    pub fn system() -> Self {
        let configuration = std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .filter(|directory| directory.is_absolute())
            .or_else(|| std::env::home_dir().map(|home| home.join(".config")));
        Self {
            session: SessionBus::Environment,
            system: LogindBus::System,
            logind: LogindSleepInhibitor::system(),
            hypridle_config: configuration.map(|directory| directory.join("hypr/hypridle.conf")),
            gnome_inhibitor_check_interval: GNOME_INHIBITOR_CHECK_INTERVAL,
            gnome_inhibitor_missing: Arc::default(),
        }
    }

    /// Reaches logind at `system` and GNOME at `session`, such as a test's private buses, with
    /// `hypridle_config` as hypridle's configuration.
    #[must_use]
    pub fn at_addresses(
        system: String,
        session: Option<String>,
        hypridle_config: Option<PathBuf>,
    ) -> Self {
        Self {
            session: session.map_or(SessionBus::None, SessionBus::Address),
            system: LogindBus::Address(system.clone()),
            logind: LogindSleepInhibitor::at_address(system),
            hypridle_config,
            gnome_inhibitor_check_interval: GNOME_INHIBITOR_CHECK_INTERVAL,
            gnome_inhibitor_missing: Arc::default(),
        }
    }

    /// Checks GNOME's inhibitor for working agents every `interval`, for a test that cannot wait
    /// as long as a server does between two checks.
    #[must_use]
    pub const fn with_gnome_inhibitor_check_interval(mut self, interval: Duration) -> Self {
        self.gnome_inhibitor_check_interval = interval;
        self
    }

    async fn desktop(&self) -> Option<Desktop> {
        if self.login_screen_in_front().await {
            return Some(Desktop::LoginScreen);
        }
        if let Some(session) = self.session.connect(SESSION_CALL_TIMEOUT).await
            && has_owner(&session, GNOME_POWER_NAME).await
        {
            return Some(Desktop::Gnome);
        }
        let config = self.hypridle_config.clone()?;
        tokio::task::spawn_blocking(hypridle_runs)
            .await
            .unwrap_or(false)
            .then_some(Desktop::Hypridle(config))
    }

    /// Whether logind's `seat0` shows the login screen, which a desktop session may run behind.
    async fn login_screen_in_front(&self) -> bool {
        let Ok(system) = self.system.connect().await else {
            return false;
        };
        let Ok(session) = active_session_properties(&system).await else {
            return false;
        };
        session
            .get("Class")
            .and_then(|class| class.downcast_ref::<&str>().ok())
            == Some(LOGIN_SCREEN_SESSION_CLASS)
    }

    /// GNOME's idle-suspend delay for the power source the machine runs on, as `gsettings` reads
    /// it; `None` when GNOME does not idle-suspend it or the settings cannot be read.
    async fn gnome_idle_suspend_delay(&self) -> Option<IdleSuspendDelay> {
        let (action_key, timeout_key) = if self.power_source().await == PowerSource::Battery {
            (
                "sleep-inactive-battery-type",
                "sleep-inactive-battery-timeout",
            )
        } else {
            ("sleep-inactive-ac-type", "sleep-inactive-ac-timeout")
        };
        let (action, timeout) = tokio::join!(read_gsetting(action_key), read_gsetting(timeout_key));
        match gnome_idle_action(action.as_deref(), timeout.as_deref()) {
            GnomeIdleAction::SleepsAfter(after) => IdleSuspendDelay::new(after),
            GnomeIdleAction::StaysAwake | GnomeIdleAction::Unreadable => None,
        }
    }

    /// Uses external power when `UPower` cannot report the power source.
    pub async fn power_source(&self) -> PowerSource {
        let Ok(system) = self.system.connect().await else {
            return PowerSource::PluggedIn;
        };
        let reply = system
            .call_method(
                Some(UPOWER_NAME),
                UPOWER_PATH,
                Some("org.freedesktop.DBus.Properties"),
                "Get",
                &(UPOWER_NAME, "OnBattery"),
            )
            .await;
        if reply
            .ok()
            .and_then(|reply| reply.body().deserialize::<OwnedValue>().ok())
            .and_then(|value| bool::try_from(value).ok())
            == Some(true)
        {
            PowerSource::Battery
        } else {
            PowerSource::PluggedIn
        }
    }
}

enum Desktop {
    LoginScreen,
    Gnome,
    Hypridle(PathBuf),
}

/// Lets the desktop idle-suspend the machine again once dropped.
pub struct DesktopIdleSuspendHold {
    _held: Held,
}

enum Held {
    Gnome { _inhibitor: GnomeSuspendInhibitor },
    Logind { _hold: LogindSleepHold },
}

/// GNOME's inhibitor of suspend, which its session manager drops once the connection that took it
/// closes, and which ends with that session manager.
struct GnomeSuspendInhibitor {
    connection: zbus::Connection,
    /// The session manager's own name on the bus when it took the inhibitor.
    session_manager: String,
}

impl GnomeSuspendInhibitor {
    /// Asks the session manager on `session` to hold suspending off for `why`; `None` without
    /// one.
    async fn take(session: &SessionBus, why: &str) -> anyhow::Result<Option<Self>> {
        let Some(connection) = session.connect(SESSION_CALL_TIMEOUT).await else {
            return Ok(None);
        };
        if !has_owner(&connection, SESSION_MANAGER_NAME).await {
            return Ok(None);
        }
        let reply = connection
            .call_method(
                Some(SESSION_MANAGER_NAME),
                SESSION_MANAGER_PATH,
                Some(SESSION_MANAGER_NAME),
                "Inhibit",
                &(
                    SESSION_INHIBITOR_APP_ID,
                    0_u32,
                    why,
                    SESSION_INHIBIT_SUSPEND,
                ),
            )
            .await
            .context("asking GNOME's session manager to hold its idle suspend off")?;
        reply
            .body()
            .deserialize::<u32>()
            .context("reading the session manager's inhibitor cookie")?;
        let session_manager = reply
            .header()
            .sender()
            .context("the session manager's answer names no sender")?
            .to_string();
        Ok(Some(Self {
            connection,
            session_manager,
        }))
    }

    /// Whether the session manager that took the inhibitor still runs, as the bus says on the
    /// connection the inhibitor lasts with.
    async fn lasts(&self) -> bool {
        let owner = self
            .connection
            .call_method(
                Some("org.freedesktop.DBus"),
                "/org/freedesktop/DBus",
                Some("org.freedesktop.DBus"),
                "GetNameOwner",
                &SESSION_MANAGER_NAME,
            )
            .await;
        owner
            .ok()
            .and_then(|reply| reply.body().deserialize::<String>().ok())
            .is_some_and(|owner| owner == self.session_manager)
    }
}

impl IdleSuspendInhibitor for DesktopIdleSuspendInhibitor {
    type Hold = DesktopIdleSuspendHold;

    async fn idle_suspend(&self) -> Option<IdleSuspend> {
        match self.desktop().await? {
            Desktop::LoginScreen => Some(IdleSuspend {
                delay: self.gnome_idle_suspend_delay().await?,
                count_start: IdleSuspendCountStart::HoldSeenOrLocalInput {
                    check_interval: LOGIN_SCREEN_SUSPEND_CHECK_INTERVAL,
                },
            }),
            Desktop::Gnome => Some(IdleSuspend {
                delay: self.gnome_idle_suspend_delay().await?,
                count_start: IdleSuspendCountStart::LocalInputOrHoldEnd,
            }),
            Desktop::Hypridle(config) => Some(IdleSuspend {
                delay: hypridle_suspend_delay(&read_bounded(&config).await?)?,
                count_start: IdleSuspendCountStart::LocalInput,
            }),
        }
    }

    /// At the login screen the hold is a logind `block-weak` inhibitor; elsewhere it is GNOME's
    /// session inhibitor when its session manager runs, and a logind block otherwise.
    async fn inhibit(&self) -> Result<DesktopIdleSuspendHold, SleepInhibitorError> {
        let mode = if self.login_screen_in_front().await {
            LogindBlockMode::BlockWeak
        } else if let Some(inhibitor) = GnomeSuspendInhibitor::take(&self.session, INHIBITOR_WHY)
            .await
            .map_err(SleepInhibitorError)?
        {
            return Ok(DesktopIdleSuspendHold {
                _held: Held::Gnome {
                    _inhibitor: inhibitor,
                },
            });
        } else {
            LogindBlockMode::Block
        };
        let hold = self
            .logind
            .inhibit_sleep(INHIBITOR_WHY, mode)
            .await
            .map_err(SleepInhibitorError)?;
        Ok(DesktopIdleSuspendHold {
            _held: Held::Logind { _hold: hold },
        })
    }
}

/// Lets the machine sleep again once dropped.
pub struct DesktopSleepHold {
    _logind: LogindSleepHold,
    _gnome_inhibitor: GnomeInhibitorChecks,
}

/// The checks that keep GNOME's inhibitor for working agents, which end, and the inhibitor with
/// them, once dropped.
struct GnomeInhibitorChecks(tokio::task::JoinHandle<()>);

impl Drop for GnomeInhibitorChecks {
    fn drop(&mut self) {
        self.0.abort();
    }
}

impl SleepInhibitor for DesktopIdleSuspendInhibitor {
    type Hold = DesktopSleepHold;

    /// The hold is logind's block, and on GNOME its session inhibitor too, taken again from a
    /// session manager that starts or replaces another during the hold; while none takes it, the
    /// block holds alone.
    async fn inhibit(&self, reason: AgentsWorking) -> Result<Self::Hold, SleepInhibitorError> {
        let logind = self.logind.inhibit(reason).await?;
        let mut gnome = GnomeInhibitorForAgents {
            session: self.session.clone(),
            why: reason.to_string(),
            missing: Arc::clone(&self.gnome_inhibitor_missing),
            inhibitor: None,
        };
        gnome.take().await;
        let checks = tokio::spawn(gnome.keep(self.gnome_inhibitor_check_interval));
        Ok(DesktopSleepHold {
            _logind: logind,
            _gnome_inhibitor: GnomeInhibitorChecks(checks),
        })
    }
}

/// GNOME's inhibitor for working agents, and what takes it.
struct GnomeInhibitorForAgents {
    session: SessionBus,
    why: String,
    missing: Arc<AtomicBool>,
    inhibitor: Option<GnomeSuspendInhibitor>,
}

impl GnomeInhibitorForAgents {
    async fn take(&mut self) {
        match GnomeSuspendInhibitor::take(&self.session, &self.why).await {
            Ok(Some(taken)) => {
                if self.missing.swap(false, Ordering::Relaxed) {
                    tracing::info!("GNOME holds its idle suspend off for the working agents again");
                }
                // Replacing the earlier inhibitor only after this one exists leaves GNOME's idle
                // count alone.
                self.inhibitor = Some(taken);
            }
            Ok(None) if self.inhibitor.is_none() => {}
            Ok(None) => {
                self.report_missing("the session manager that held it left the session bus");
            }
            Err(error) => self.report_missing(&format!("{error:#}")),
        }
    }

    /// Takes the inhibitor again every `check_interval` while there is none or it no longer
    /// lasts, until the task this runs in is aborted.
    async fn keep(mut self, check_interval: Duration) {
        loop {
            tokio::time::sleep(check_interval).await;
            if let Some(held) = &self.inhibitor
                && held.lasts().await
            {
                continue;
            }
            self.take().await;
        }
    }

    /// Says once, until GNOME takes the inhibitor again, that the agents' block holds alone on a
    /// machine with GNOME's session manager.
    fn report_missing(&self, error: &str) {
        if self.missing.swap(true, Ordering::Relaxed) {
            tracing::debug!(
                error,
                "working agents still hold sleep off without GNOME's inhibitor"
            );
        } else {
            tracing::warn!(
                error,
                "working agents hold sleep off without GNOME's inhibitor, so GNOME may give up an \
                 idle suspend that their sleep block refuses; asking for it again"
            );
        }
    }
}

async fn has_owner(connection: &zbus::Connection, name: &str) -> bool {
    let reply = tokio::time::timeout(
        LOGIND_CALL_TIMEOUT,
        connection.call_method(
            Some("org.freedesktop.DBus"),
            "/org/freedesktop/DBus",
            Some("org.freedesktop.DBus"),
            "NameHasOwner",
            &name,
        ),
    )
    .await;
    reply
        .ok()
        .and_then(Result::ok)
        .and_then(|reply| reply.body().deserialize::<bool>().ok())
        .unwrap_or(false)
}

/// Whether a process named `hypridle` runs.
fn hypridle_runs() -> bool {
    let Ok(processes) = std::fs::read_dir("/proc") else {
        return false;
    };
    processes
        .flatten()
        .take(PROCESSES_SCANNED_MAX)
        .filter(|process| {
            process
                .file_name()
                .to_str()
                .is_some_and(|name| name.bytes().all(|byte| byte.is_ascii_digit()))
        })
        .any(|process| {
            std::fs::read_to_string(process.path().join("comm"))
                .is_ok_and(|name| name.trim_end() == "hypridle")
        })
}

async fn read_bounded(path: &Path) -> Option<String> {
    let metadata = tokio::fs::metadata(path).await.ok()?;
    if metadata.len() > HYPRIDLE_CONFIG_BYTES_MAX {
        return None;
    }
    tokio::fs::read_to_string(path).await.ok()
}

/// The shortest timeout of a hypridle `listener` whose `on-timeout` suspends or hibernates the
/// machine through `systemctl` or `loginctl`; `None` when no listener does. Files named by
/// `source` are not followed.
fn hypridle_suspend_delay(config: &str) -> Option<IdleSuspendDelay> {
    let mut shortest: Option<IdleSuspendDelay> = None;
    let mut listener: Option<(Option<u64>, bool)> = None;
    for line in config.lines() {
        let line = line.split('#').next().unwrap_or_default().trim();
        if listener.is_none() {
            if line.strip_prefix("listener").map(str::trim) == Some("{") {
                listener = Some((None, false));
            }
            continue;
        }
        if line == "}" {
            if let Some((Some(seconds), true)) = listener.take()
                && let Some(delay) = IdleSuspendDelay::new(Duration::from_secs(seconds))
            {
                shortest = Some(shortest.map_or(delay, |shortest| shortest.min(delay)));
            }
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let value = value.trim();
        match (key.trim(), listener.as_mut()) {
            ("timeout", Some((timeout, _))) => *timeout = value.parse().ok(),
            ("on-timeout", Some((_, suspends))) => *suspends = command_suspends(value),
            _ => {}
        }
    }
    shortest
}

/// Whether `command` asks `systemctl` or `loginctl` to suspend or hibernate the machine.
fn command_suspends(command: &str) -> bool {
    let words: Vec<&str> = command
        .split(|character: char| character.is_whitespace() || ";&|".contains(character))
        .filter(|word| !word.is_empty())
        .collect();
    words.windows(2).any(|pair| {
        matches!(pair[0], "systemctl" | "loginctl")
            && matches!(
                pair[1],
                "suspend" | "hibernate" | "hybrid-sleep" | "suspend-then-hibernate"
            )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hypridles_idle_suspend_is_its_shortest_listener_that_suspends() {
        let config = "
general {
    after_sleep_cmd = hyprctl dispatch dpms on # wakes the screens
}
listener {
    timeout = 300
    on-timeout = hyprctl dispatch dpms off
}
listener {
    timeout = 1800
    on-timeout = systemctl suspend
}
listener {
    timeout = 900 # sooner
    on-timeout = loginctl lock-session && systemctl suspend-then-hibernate
}
";
        assert_eq!(
            hypridle_suspend_delay(config).map(IdleSuspendDelay::get),
            Some(Duration::from_mins(15))
        );
    }

    #[test]
    fn hypridle_without_a_listener_that_suspends_never_idle_suspends() {
        assert_eq!(
            hypridle_suspend_delay(
                "listener {\n    timeout = 300\n    on-timeout = notify-send away\n}\n"
            ),
            None
        );
        assert_eq!(
            hypridle_suspend_delay("listener {\n    on-timeout = systemctl suspend\n}\n"),
            None,
            "a listener without a timeout never fires"
        );
        assert_eq!(
            hypridle_suspend_delay(
                "listener {\n    timeout = 600\n    on-timeout = notify-send 'systemctl'\n}\n"
            ),
            None
        );
    }
}
