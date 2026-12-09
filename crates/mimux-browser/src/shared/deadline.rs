//! Bounded waits: a future raced against a browser timer, so a browser API or a box that stops
//! answering cannot hold its caller forever.

use std::pin::pin;

use futures_util::future::{Either, select};
use gloo_timers::future::TimeoutFuture;

/// The timer ran out before the future it bounded finished.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct TimedOut;

/// Waits for `future` at most `timeout_ms`. A future that finishes as the timer runs out wins,
/// and one that loses is dropped before this returns.
pub(crate) async fn within<F: Future>(
    timeout_ms: impl Into<u64>,
    future: F,
) -> Result<F::Output, TimedOut> {
    let timeout = TimeoutFuture::new(u32::try_from(timeout_ms.into()).unwrap_or(u32::MAX));
    match select(pin!(future), timeout).await {
        Either::Left((output, _)) => Ok(output),
        Either::Right(((), _)) => Err(TimedOut),
    }
}

/// Waits for `future` at most `timeout_ms`, failing with `timed_out` after that.
pub(crate) async fn bounded<T, E>(
    future: impl Future<Output = Result<T, E>>,
    timeout_ms: u64,
    timed_out: impl FnOnce() -> E,
) -> Result<T, E> {
    within(timeout_ms, future)
        .await
        .unwrap_or_else(|TimedOut| Err(timed_out()))
}
