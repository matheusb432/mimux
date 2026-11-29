use mimux_models::sleep_hold::IdleSuspendDelay;

use super::SleepInhibitorError;

/// Holds off this machine's desktop suspending it after nobody used its own keyboard and mouse
/// for a while, and only that.
pub trait IdleSuspendInhibitor: Send + Sync + 'static {
    /// Lets the desktop idle-suspend the machine again once dropped.
    type Hold: Send + 'static;

    /// How long the desktop waits before it idle-suspends the machine, as it stands now, or
    /// `None` when it does not, or when no desktop this build knows runs.
    fn idle_suspend_delay(&self) -> impl Future<Output = Option<IdleSuspendDelay>> + Send;

    /// Holds the desktop's idle suspend off, leaving its screen blanking and locking alone.
    fn inhibit(&self) -> impl Future<Output = Result<Self::Hold, SleepInhibitorError>> + Send;
}
