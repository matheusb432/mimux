use mimux_models::agents::AgentsWorking;
use thiserror::Error;

/// Holds this machine's sleep off for as long as a hold lives.
pub trait SleepInhibitor: Send + Sync + 'static {
    /// Lets the machine sleep again once dropped.
    type Hold: Send + 'static;

    fn inhibit(
        &self,
        reason: AgentsWorking,
    ) -> impl Future<Output = Result<Self::Hold, SleepInhibitorError>> + Send;
}

#[derive(Debug, Error)]
#[error("could not hold sleep off")]
pub struct SleepInhibitorError(#[source] pub anyhow::Error);
