//! Holds this machine's desktop off idle-suspending it, for while one of its terminals is in use
//! from another device.
//!
//! GNOME's power daemon leaves its sleep timer unarmed while a session inhibitor that names
//! suspend is held, and arms it again once none is, counted on the compositor's idle time, which
//! restarts whenever the session's inhibitors change, so the machine suspends its whole delay
//! after the hold ends. A logind `sleep` block would instead have GNOME give up the suspend it
//! tries during the hold until the next stretch without that input. hypridle's own inhibitors stop
//! its screen blanking too, so a hypridle desktop is held through that block, after which hypridle
//! runs its suspend command only once another of its timeouts passes.

use std::{
    path::{Path, PathBuf},
    time::Duration,
};

use anyhow::Context as _;
use mimux_application::ports::{IdleSuspendInhibitor, SleepInhibitorError};
use mimux_models::sleep_hold::{IdleSuspend, IdleSuspendCountStart, IdleSuspendDelay};
use zbus::zvariant::OwnedValue;

use crate::{
    logind_power_events::{GnomeIdleAction, SessionBus, gnome_idle_action, read_gsetting},
    logind_sleep_inhibitor::{
        LOGIND_CALL_TIMEOUT, LogindBus, LogindSleepHold, LogindSleepInhibitor,
    },
};

/// The name GNOME's power daemon, which idle-suspends the machine, holds on the session bus.
const GNOME_POWER_NAME: &str = "org.gnome.SettingsDaemon.Power";
const SESSION_MANAGER_NAME: &str = "org.gnome.SessionManager";
const SESSION_MANAGER_PATH: &str = "/org/gnome/SessionManager";
/// The session manager's flag that inhibits suspending, apart from idleness and logging out.
const SESSION_INHIBIT_SUSPEND: u32 = 4;
const SESSION_INHIBITOR_APP_ID: &str = "mimux";
/// What GNOME and `systemd-inhibit --list` show for the hold.
const INHIBITOR_WHY: &str = "a terminal on this computer is in use";
const UPOWER_NAME: &str = "org.freedesktop.UPower";
const UPOWER_PATH: &str = "/org/freedesktop/UPower";
/// Bounds each call on the session bus.
const SESSION_CALL_TIMEOUT: Duration = Duration::from_secs(2);
/// Bounds the processes looked through for hypridle.
const PROCESSES_SCANNED_MAX: usize = 65_536;
/// Bounds the hypridle configuration read.
const HYPRIDLE_CONFIG_BYTES_MAX: u64 = 1024 * 1024;

/// Reads and holds off the idle suspend of GNOME, when its power daemon runs on the session bus,
/// or of hypridle, when it runs.
pub struct DesktopIdleSuspendInhibitor {
    session: SessionBus,
    system: LogindBus,
    logind: LogindSleepInhibitor,
    hypridle_config: Option<PathBuf>,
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
        }
    }

    async fn desktop(&self) -> Option<Desktop> {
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

    /// Whether the machine runs on its battery, as `UPower` says; on its charger when it cannot.
    async fn on_battery(&self) -> bool {
        let Ok(system) = self.system.connect().await else {
            return false;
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
        reply
            .ok()
            .and_then(|reply| reply.body().deserialize::<OwnedValue>().ok())
            .and_then(|value| bool::try_from(value).ok())
            .unwrap_or(false)
    }

    async fn inhibit_gnome(&self) -> anyhow::Result<Option<DesktopIdleSuspendHold>> {
        let Some(session) = self.session.connect(SESSION_CALL_TIMEOUT).await else {
            return Ok(None);
        };
        if !has_owner(&session, SESSION_MANAGER_NAME).await {
            return Ok(None);
        }
        session
            .call_method(
                Some(SESSION_MANAGER_NAME),
                SESSION_MANAGER_PATH,
                Some(SESSION_MANAGER_NAME),
                "Inhibit",
                &(
                    SESSION_INHIBITOR_APP_ID,
                    0_u32,
                    INHIBITOR_WHY,
                    SESSION_INHIBIT_SUSPEND,
                ),
            )
            .await
            .context("asking GNOME's session manager to hold its idle suspend off")?
            .body()
            .deserialize::<u32>()
            .context("reading the session manager's inhibitor cookie")?;
        Ok(Some(DesktopIdleSuspendHold {
            _held: Held::Gnome {
                _connection: session,
            },
        }))
    }
}

enum Desktop {
    Gnome,
    Hypridle(PathBuf),
}

/// Lets the desktop idle-suspend the machine again once dropped.
pub struct DesktopIdleSuspendHold {
    _held: Held,
}

enum Held {
    /// The session manager drops the inhibitor once the connection that took it closes.
    Gnome {
        _connection: zbus::Connection,
    },
    Logind {
        _hold: LogindSleepHold,
    },
}

impl IdleSuspendInhibitor for DesktopIdleSuspendInhibitor {
    type Hold = DesktopIdleSuspendHold;

    async fn idle_suspend(&self) -> Option<IdleSuspend> {
        match self.desktop().await? {
            Desktop::Gnome => {
                let on_battery = self.on_battery().await;
                let (action_key, timeout_key) = if on_battery {
                    (
                        "sleep-inactive-battery-type",
                        "sleep-inactive-battery-timeout",
                    )
                } else {
                    ("sleep-inactive-ac-type", "sleep-inactive-ac-timeout")
                };
                let (action, timeout) =
                    tokio::join!(read_gsetting(action_key), read_gsetting(timeout_key));
                match gnome_idle_action(action.as_deref(), timeout.as_deref()) {
                    GnomeIdleAction::SleepsAfter(after) => Some(IdleSuspend {
                        delay: IdleSuspendDelay::new(after)?,
                        count_start: IdleSuspendCountStart::LocalInputOrHoldEnd,
                    }),
                    GnomeIdleAction::StaysAwake | GnomeIdleAction::Unreadable => None,
                }
            }
            Desktop::Hypridle(config) => Some(IdleSuspend {
                delay: hypridle_suspend_delay(&read_bounded(&config).await?)?,
                count_start: IdleSuspendCountStart::LocalInput,
            }),
        }
    }

    async fn inhibit(&self) -> Result<DesktopIdleSuspendHold, SleepInhibitorError> {
        if let Some(hold) = self.inhibit_gnome().await.map_err(SleepInhibitorError)? {
            return Ok(hold);
        }
        let hold = self
            .logind
            .inhibit_sleep(INHIBITOR_WHY)
            .await
            .map_err(SleepInhibitorError)?;
        Ok(DesktopIdleSuspendHold {
            _held: Held::Logind { _hold: hold },
        })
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
                "listener {\n    timeout = 300\n    on-timeout = harbor away-limit away\n}\n"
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
