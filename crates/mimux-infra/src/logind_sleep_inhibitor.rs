//! Holds sleep off through a logind `sleep` block inhibitor, which logind drops once the file it
//! hands out closes, so a crashed server holds nothing.

use std::time::Duration;

use anyhow::Context as _;
use mimux_application::ports::{SleepInhibitor, SleepInhibitorError};
use mimux_models::agents::AgentsWorking;
use zbus::zvariant::OwnedFd;

const LOGIND_CALL_TIMEOUT: Duration = Duration::from_secs(5);

enum LogindBus {
    System,
    Address(String),
}

pub struct LogindSleepInhibitor {
    bus: LogindBus,
}

impl LogindSleepInhibitor {
    /// Reaches logind on the system bus, or on the bus `DBUS_SYSTEM_BUS_ADDRESS` names.
    #[must_use]
    pub const fn system() -> Self {
        Self {
            bus: LogindBus::System,
        }
    }

    /// Reaches logind on the bus at `address`, such as a test's private bus.
    #[must_use]
    pub const fn at_address(address: String) -> Self {
        Self {
            bus: LogindBus::Address(address),
        }
    }

    async fn connect(&self) -> zbus::Result<zbus::Connection> {
        let builder = match &self.bus {
            LogindBus::System => zbus::connection::Builder::system()?,
            LogindBus::Address(address) => zbus::connection::Builder::address(address.as_str())?,
        };
        builder.method_timeout(LOGIND_CALL_TIMEOUT).build().await
    }

    async fn inhibit_sleep(&self, reason: AgentsWorking) -> anyhow::Result<LogindSleepHold> {
        // The call timeout leaves the connection's own handshake unbounded.
        let connection = tokio::time::timeout(LOGIND_CALL_TIMEOUT, self.connect())
            .await
            .context("logind's bus did not answer in time")?
            .context("connecting to logind's bus")?;
        let reply = connection
            .call_method(
                Some("org.freedesktop.login1"),
                "/org/freedesktop/login1",
                Some("org.freedesktop.login1.Manager"),
                "Inhibit",
                &("sleep", "mimux", reason.to_string(), "block"),
            )
            .await
            .context("asking logind for a sleep inhibitor")?;
        let file = reply
            .body()
            .deserialize::<OwnedFd>()
            .context("reading logind's inhibitor file")?;
        Ok(LogindSleepHold { _file: file })
    }
}

/// Closes logind's inhibitor file once dropped, which ends the inhibitor.
pub struct LogindSleepHold {
    _file: OwnedFd,
}

impl SleepInhibitor for LogindSleepInhibitor {
    type Hold = LogindSleepHold;

    async fn inhibit(&self, reason: AgentsWorking) -> Result<Self::Hold, SleepInhibitorError> {
        self.inhibit_sleep(reason)
            .await
            .map_err(SleepInhibitorError)
    }
}
