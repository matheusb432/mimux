use mimux_models::sleep_hold::IdleSuspend;

use super::SleepInhibitorError;

/// Holds off this machine's desktop suspending it after nobody used its own keyboard and mouse
/// for a while. A hold may refuse other suspends too, which the adapter that takes it documents.
pub trait IdleSuspendInhibitor: Send + Sync + 'static {
    /// Lets the desktop idle-suspend the machine again once dropped.
    type Hold: Send + 'static;

    /// How the desktop idle-suspends the machine, as it stands now, or `None` when it does not,
    /// or when no desktop this build knows runs.
    fn idle_suspend(&self) -> impl Future<Output = Option<IdleSuspend>> + Send;

    /// Holds the desktop's idle suspend off, leaving its screen blanking and locking alone.
    fn inhibit(&self) -> impl Future<Output = Result<Self::Hold, SleepInhibitorError>> + Send;
}
