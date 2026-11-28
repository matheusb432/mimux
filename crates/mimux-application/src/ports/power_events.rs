use std::time::Duration;

use mimux_models::RemoteHostPowerDown;
use thiserror::Error;

/// What this machine's power manager says it is about to do, or did.
pub enum PowerEvent<Hold> {
    /// The machine goes down once `hold` drops, or once the power manager stops waiting for it
    /// `wait_max` after `signaled_at`, when it said how long that is.
    GoingDown {
        down: RemoteHostPowerDown,
        hold: Hold,
        wait_max: Option<Duration>,
        /// When the power manager said so, before learning `down`'s reason took its time.
        signaled_at: tokio::time::Instant,
    },
    /// The machine resumed from sleep, or a shutdown it began was cancelled.
    Woke,
}

/// This machine's power changes in turn, from one connection to its power manager.
pub trait PowerEvents: Send + 'static {
    /// Lets the machine go down once dropped.
    type Hold: Send + 'static;

    /// The next change; an error once the connection is lost, which drops what it held.
    fn next_event(
        &mut self,
    ) -> impl Future<Output = Result<PowerEvent<Self::Hold>, PowerEventsError>> + Send;
}

/// Connects to this machine's power manager.
pub trait PowerEventSource: Send + Sync + 'static {
    type Events: PowerEvents;

    fn open(&self) -> impl Future<Output = Result<Self::Events, PowerEventsError>> + Send;
}

#[derive(Debug, Error)]
#[error("could not follow this machine's power changes")]
pub struct PowerEventsError(#[source] pub anyhow::Error);
