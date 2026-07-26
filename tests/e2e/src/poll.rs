//! Bounded waits.
//!
//! `playwright-rs` 0.15 ships auto-retrying assertions for locators but no
//! `wait_for_function` and no `to_be_attached`. These helpers cover the gap and
//! give every wait an explicit deadline, so a stalled condition fails with its
//! own label instead of hanging until the harness timeout.

use std::{future::Future, time::Duration};

use anyhow::{Result, bail};

/// How often a polled condition is re-evaluated.
pub const INTERVAL: Duration = Duration::from_millis(100);

/// The default ceiling for a polled condition, matching the retired
/// `playwright.config.ts` per-test timeout.
pub const TIMEOUT: Duration = Duration::from_secs(30);

/// Polls `condition` until it yields `true` or `timeout` elapses.
///
/// `label` names the condition in the timeout error; write it as the state
/// being awaited ("the PTY socket sent its initial resize frame") so a failure
/// reads as a missing state rather than a bare timeout.
///
/// # Errors
///
/// Returns an error when `timeout` elapses before `condition` yields `true`, or
/// when `condition` itself fails.
pub async fn until<F, Fut>(label: &str, timeout: Duration, mut condition: F) -> Result<()>
where
    F: FnMut() -> Fut,
    Fut: Future<Output = Result<bool>>,
{
    let deadline = tokio::time::Instant::now() + timeout;
    loop {
        if condition().await? {
            return Ok(());
        }
        if tokio::time::Instant::now() >= deadline {
            bail!("timed out after {timeout:?} waiting for {label}");
        }
        tokio::time::sleep(INTERVAL).await;
    }
}

/// Polls a synchronous predicate until it holds. Suits shared capture buffers,
/// where the condition reads a `Mutex` rather than the browser.
///
/// # Errors
///
/// Returns an error when `timeout` elapses before `predicate` returns `true`.
pub async fn until_sync<F>(label: &str, timeout: Duration, mut predicate: F) -> Result<()>
where
    F: FnMut() -> bool,
{
    let deadline = tokio::time::Instant::now() + timeout;
    loop {
        if predicate() {
            return Ok(());
        }
        if tokio::time::Instant::now() >= deadline {
            bail!("timed out after {timeout:?} waiting for {label}");
        }
        tokio::time::sleep(INTERVAL).await;
    }
}

/// Advances wall-clock time on purpose.
///
/// Reserved for behavior that is *defined* by elapsed time, such as whether
/// holding a key long enough produces auto-repeat. Never use it to let the
/// interface settle; poll for the settled state instead.
pub async fn advance(duration: Duration) {
    tokio::time::sleep(duration).await;
}
