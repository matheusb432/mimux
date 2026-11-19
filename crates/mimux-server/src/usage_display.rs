//! Follows the account choice native surfaces save on this machine, which the usage stream
//! carries so browsers show the same accounts.

use std::{sync::Arc, time::Duration};

use mimux_infra::usage_display::UsageDisplayFile;
use mimux_wire::usage_display::AccountsShown;
use tokio::sync::watch;
use tokio_util::sync::CancellationToken;

/// How long a saved choice may take to reach the stream; the file is a few hundred bytes.
const USAGE_DISPLAY_READ_INTERVAL: Duration = Duration::from_secs(2);

struct UsageDisplayFollowerInner {
    file: Option<UsageDisplayFile>,
    accounts_shown: watch::Sender<AccountsShown>,
}

/// Publishes the saved account choice; [`UsageDisplayFollower::run`] rereads it.
#[derive(Clone)]
pub(crate) struct UsageDisplayFollower(Arc<UsageDisplayFollowerInner>);

impl UsageDisplayFollower {
    /// Reads `file` once, so the first stream response already carries the choice; without a
    /// file every account shows.
    pub(crate) fn new(file: Option<UsageDisplayFile>) -> Self {
        let accounts_shown = file
            .as_ref()
            .map_or_default(UsageDisplayFile::read_accounts_shown);
        Self(Arc::new(UsageDisplayFollowerInner {
            file,
            accounts_shown: watch::Sender::new(accounts_shown),
        }))
    }

    pub(crate) fn subscribe(&self) -> watch::Receiver<AccountsShown> {
        self.0.accounts_shown.subscribe()
    }

    /// Rereads the file and publishes a changed choice, until cancelled.
    pub(crate) async fn run(self, cancellation: CancellationToken) {
        let Some(file) = self.0.file.clone() else {
            return;
        };
        loop {
            tokio::select! {
                () = cancellation.cancelled() => return,
                () = tokio::time::sleep(USAGE_DISPLAY_READ_INTERVAL) => {}
            }
            let file = file.clone();
            let Ok(accounts_shown) =
                tokio::task::spawn_blocking(move || file.read_accounts_shown()).await
            else {
                return;
            };
            self.0.accounts_shown.send_if_modified(|current| {
                let changed = *current != accounts_shown;
                *current = accounts_shown;
                changed
            });
        }
    }
}
