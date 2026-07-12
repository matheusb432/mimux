use tokio_util::sync::CancellationToken;

/// The bridge's single teardown owner: one token, cloned to every task and the
/// reader thread. Any of them can `cancel()`; the reason a stop happened is no
/// longer tracked here — it now comes from the core's `Stop` output, which the
/// driver logs.
#[derive(Clone, Debug)]
pub(super) struct BridgeCancellation {
    token: CancellationToken,
}

impl BridgeCancellation {
    pub(super) fn new() -> Self {
        Self {
            token: CancellationToken::new(),
        }
    }

    pub(super) fn cancel(&self) {
        self.token.cancel();
    }

    pub(super) async fn cancelled(&self) {
        self.token.cancelled().await;
    }

    pub(super) fn child_token(&self) -> CancellationToken {
        self.token.child_token()
    }
}

#[cfg(test)]
mod tests {
    use super::BridgeCancellation;

    #[tokio::test]
    async fn cancel_wakes_waiters() {
        let shutdown = BridgeCancellation::new();
        let waiter = shutdown.clone();

        let wait = tokio::spawn(async move {
            waiter.cancelled().await;
        });

        shutdown.cancel();
        wait.await.unwrap();
    }

    #[test]
    fn child_token_is_cancelled_by_owner() {
        let shutdown = BridgeCancellation::new();
        let token = shutdown.child_token();

        shutdown.cancel();

        assert!(token.is_cancelled());
    }
}
