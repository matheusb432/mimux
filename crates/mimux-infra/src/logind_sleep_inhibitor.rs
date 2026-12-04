//! Holds sleep off through a logind `sleep` inhibitor in a block mode, which logind drops once the
//! file it hands out closes, so a crashed server holds nothing.

use std::time::Duration;

use anyhow::Context as _;
use mimux_application::ports::{SleepInhibitor, SleepInhibitorError};
use mimux_models::agents::AgentsWorking;
use zbus::zvariant::OwnedFd;

pub(crate) const LOGIND_CALL_TIMEOUT: Duration = Duration::from_secs(5);

/// How a logind `sleep` inhibitor holds sleep off.
#[derive(Clone, Copy, Debug)]
pub(crate) enum LogindBlockMode {
    /// Refuses every suspend request that respects inhibitors.
    Block,
    /// Shows in logind's `BlockWeakInhibited`, for those who read it, and refuses nothing the user
    /// or a privileged caller asks for.
    BlockWeak,
}

impl LogindBlockMode {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Block => "block",
            Self::BlockWeak => "block-weak",
        }
    }
}

/// The bus logind is reached on.
pub(crate) enum LogindBus {
    /// The system bus, or the bus `DBUS_SYSTEM_BUS_ADDRESS` names.
    System,
    Address(String),
}

impl LogindBus {
    /// Connects within [`LOGIND_CALL_TIMEOUT`], which also bounds each call on the connection.
    pub(crate) async fn connect(&self) -> anyhow::Result<zbus::Connection> {
        let builder = match self {
            Self::System => zbus::connection::Builder::system(),
            Self::Address(address) => zbus::connection::Builder::address(address.as_str()),
        }
        .context("naming logind's bus")?;
        // The call timeout leaves the connection's own handshake unbounded.
        tokio::time::timeout(
            LOGIND_CALL_TIMEOUT,
            builder.method_timeout(LOGIND_CALL_TIMEOUT).build(),
        )
        .await
        .context("logind's bus did not answer in time")?
        .context("connecting to logind's bus")
    }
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

    /// Takes a `sleep` inhibitor in `mode` that `systemd-inhibit --list` shows with `why`.
    pub(crate) async fn inhibit_sleep(
        &self,
        why: &str,
        mode: LogindBlockMode,
    ) -> anyhow::Result<LogindSleepHold> {
        let connection = self.bus.connect().await?;
        let reply = connection
            .call_method(
                Some("org.freedesktop.login1"),
                "/org/freedesktop/login1",
                Some("org.freedesktop.login1.Manager"),
                "Inhibit",
                &("sleep", "mimux", why, mode.as_str()),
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
        self.inhibit_sleep(&reason.to_string(), LogindBlockMode::Block)
            .await
            .map_err(SleepInhibitorError)
    }
}
