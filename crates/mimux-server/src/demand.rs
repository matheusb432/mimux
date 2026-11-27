//! Counts who wants a background observation of another host, so it runs only while someone
//! does.

use std::{sync::Arc, time::Duration};

use tokio::sync::watch;

/// How many holders of an [`Interest`] want an observation.
#[derive(Clone, Debug)]
pub(crate) struct Demand(Arc<watch::Sender<usize>>);

impl Default for Demand {
    fn default() -> Self {
        Self(Arc::new(watch::Sender::new(0)))
    }
}

impl Demand {
    pub(crate) fn register(&self) -> Interest {
        self.0.send_modify(|holders| *holders += 1);
        Interest(Arc::clone(&self.0))
    }

    pub(crate) fn is_wanted(&self) -> bool {
        *self.0.borrow() > 0
    }

    pub(crate) fn subscribe(&self) -> watch::Receiver<usize> {
        self.0.subscribe()
    }
}

/// One holder's want of an observation, withdrawn when dropped.
#[derive(Debug)]
pub(crate) struct Interest(Arc<watch::Sender<usize>>);

impl Drop for Interest {
    fn drop(&mut self) {
        self.0
            .send_modify(|holders| *holders = holders.saturating_sub(1));
    }
}

/// Waits until someone wants the observation `holders` counts for.
pub(crate) async fn arrived(holders: &mut watch::Receiver<usize>) {
    if holders.wait_for(|count| *count > 0).await.is_err() {
        std::future::pending::<()>().await;
    }
}

/// Waits until whether anyone wants the observation `holders` counts for differs from `wanted`.
pub(crate) async fn turned(holders: &mut watch::Receiver<usize>, wanted: bool) {
    if holders
        .wait_for(|count| (*count > 0) != wanted)
        .await
        .is_err()
    {
        std::future::pending::<()>().await;
    }
}

/// Resolves once nobody has wanted the observation `holders` counts for during `linger`.
pub(crate) async fn gone_for(holders: &mut watch::Receiver<usize>, linger: Duration) {
    loop {
        if holders.wait_for(|count| *count == 0).await.is_err() {
            return std::future::pending().await;
        }
        tokio::select! {
            () = tokio::time::sleep(linger) => return,
            () = arrived(holders) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LINGER: Duration = Duration::from_secs(30);

    /// Whether `waiting` resolves within `limit` of paused time.
    async fn resolves_within(waiting: impl Future<Output = ()>, limit: Duration) -> bool {
        tokio::time::timeout(limit, waiting).await.is_ok()
    }

    #[tokio::test(start_paused = true)]
    async fn an_observation_starts_with_its_first_holder_and_outlasts_its_last_briefly() {
        let demand = Demand::default();
        let mut holders = demand.subscribe();
        let hour = Duration::from_hours(1);
        assert!(!resolves_within(arrived(&mut holders), hour).await);

        let first = demand.register();
        let second = demand.register();
        assert!(demand.is_wanted());
        assert!(resolves_within(arrived(&mut holders), Duration::ZERO).await);
        drop(first);
        assert!(!resolves_within(gone_for(&mut holders, LINGER), hour).await);

        drop(second);
        assert!(!demand.is_wanted());
        let almost = LINGER.saturating_sub(Duration::from_secs(1));
        assert!(!resolves_within(gone_for(&mut holders, LINGER), almost).await);
        assert!(resolves_within(gone_for(&mut holders, LINGER), LINGER).await);
    }

    #[tokio::test(start_paused = true)]
    async fn a_holder_returning_within_the_linger_restarts_it() {
        let demand = Demand::default();
        let mut holders = demand.subscribe();
        let started = tokio::time::Instant::now();
        let gone = async {
            gone_for(&mut holders, LINGER).await;
            tokio::time::Instant::now()
        };
        let returning = async {
            tokio::time::sleep(Duration::from_secs(10)).await;
            let interest = demand.register();
            tokio::time::sleep(Duration::from_secs(5)).await;
            drop(interest);
            std::future::pending::<()>().await;
        };
        let ended = tokio::select! {
            ended = gone => ended,
            () = returning => unreachable!(),
        };
        assert_eq!(ended - started, Duration::from_secs(15) + LINGER);
    }
}
