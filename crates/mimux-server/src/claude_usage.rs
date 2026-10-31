//! This machine's Claude accounts' plan usage: what their sessions' status lines report, and for
//! the accounts `usage.accounts` lists, what the fetcher reads.

use std::{
    path::Path,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use mimux_application::{
    claude_usage::refresh_claude_usage::{
        self, CLAUDE_CREDENTIALS_CHECK_INTERVAL, CLAUDE_USAGE_REFRESH_INTERVAL,
        ClaudeUsageRefreshError, RefreshClaudeUsage,
    },
    ports::{ClaudeCredentialsFingerprint, ClaudeUsageClient, ClaudeUsageFetchError},
};
use mimux_infra::{claude_usage::ClaudeUsage, hermetic::NullClaudeUsageClient};
use mimux_models::{
    agents::{AgentTime, ClaudeHome},
    claude_usage::{
        ClaudeAccount, ClaudeUsageLedger, ClaudeUsageSnapshot, UsageFailure, UsageWindows,
    },
};
use mimux_wire::claude_usage::ClaudeUsageReport;
use tokio::sync::{Notify, watch};
use tokio_util::sync::CancellationToken;

/// Reads the listed accounts' usage through the network and `claude`, or, in hermetic mode, not
/// at all.
pub(crate) enum ConfiguredClaudeUsageClient {
    Claude(ClaudeUsage),
    Null(NullClaudeUsageClient),
}

impl ClaudeUsageClient for ConfiguredClaudeUsageClient {
    async fn fetch_usage(
        &self,
        account: &ClaudeAccount,
    ) -> Result<UsageWindows, ClaudeUsageFetchError> {
        match self {
            Self::Claude(client) => client.fetch_usage(account).await,
            Self::Null(client) => client.fetch_usage(account).await,
        }
    }

    async fn credentials_fingerprint(
        &self,
        account: &ClaudeAccount,
    ) -> Option<ClaudeCredentialsFingerprint> {
        match self {
            Self::Claude(client) => client.credentials_fingerprint(account).await,
            Self::Null(client) => client.credentials_fingerprint(account).await,
        }
    }
}

/// The accounts `usage.accounts` lists, under the same configuration rules as the remote hosts.
pub(crate) fn configured_accounts(hermetic: bool) -> Vec<ClaudeAccount> {
    let override_path = std::env::var_os("MIMUX_CONFIG").filter(|path| !path.is_empty());
    if hermetic && override_path.is_none() {
        return Vec::new();
    }
    let path = match mimux_infra::remote_hosts::config_path(override_path) {
        Ok(path) => path,
        Err(error) => {
            tracing::error!(%error, "ignoring the configured Claude accounts");
            return Vec::new();
        }
    };
    mimux_infra::claude_usage::accounts::read(Path::new(&path)).unwrap_or_else(|error| {
        tracing::error!(
            error = format!("{:#}", anyhow::Error::new(error)),
            "ignoring the configured Claude accounts"
        );
        Vec::new()
    })
}

/// The fetcher for `accounts`: none without listed accounts, since it reads OAuth tokens and
/// calls an unofficial endpoint.
pub(crate) fn compose_client(
    hermetic: bool,
    accounts: &[ClaudeAccount],
) -> Option<ConfiguredClaudeUsageClient> {
    if accounts.is_empty() {
        return None;
    }
    if hermetic {
        return Some(ConfiguredClaudeUsageClient::Null(NullClaudeUsageClient));
    }
    match ClaudeUsage::new() {
        Ok(client) => Some(ConfiguredClaudeUsageClient::Claude(client)),
        Err(error) => {
            tracing::error!(
                error = format!("{error:#}"),
                "Claude usage cannot be fetched"
            );
            None
        }
    }
}

struct ClaudeUsageMonitorInner {
    ledger: Mutex<ClaudeUsageLedger>,
    snapshot: watch::Sender<ClaudeUsageSnapshot>,
    /// Wakes the publisher, whose next change a record may move earlier.
    recorded: Notify,
    listed: Vec<ClaudeAccount>,
    client: Option<ConfiguredClaudeUsageClient>,
}

/// Records and publishes usage; [`ClaudeUsageMonitor::run`] refreshes the listed accounts and
/// republishes as samples turn out of date.
#[derive(Clone)]
pub(crate) struct ClaudeUsageMonitor(Arc<ClaudeUsageMonitorInner>);

fn now() -> AgentTime {
    let micros = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| {
            i64::try_from(elapsed.as_micros()).unwrap_or(i64::MAX)
        });
    AgentTime::from_unix_micros(micros)
}

fn later(time: AgentTime, delay: Duration) -> AgentTime {
    let micros = i64::try_from(delay.as_micros()).unwrap_or(i64::MAX);
    AgentTime::from_unix_micros(time.unix_micros().saturating_add(micros))
}

impl ClaudeUsageMonitor {
    pub(crate) fn new(
        listed: Vec<ClaudeAccount>,
        client: Option<ConfiguredClaudeUsageClient>,
        default_home: Option<ClaudeHome>,
    ) -> Self {
        let ledger = ClaudeUsageLedger::new(listed.clone(), default_home);
        let snapshot = ledger.snapshot_at(now());
        Self(Arc::new(ClaudeUsageMonitorInner {
            ledger: Mutex::new(ledger),
            snapshot: watch::Sender::new(snapshot),
            recorded: Notify::new(),
            listed,
            client,
        }))
    }

    pub(crate) fn subscribe(&self) -> watch::Receiver<ClaudeUsageSnapshot> {
        self.0.snapshot.subscribe()
    }

    fn lock(&self) -> MutexGuard<'_, ClaudeUsageLedger> {
        self.0.ledger.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn report(&self, report: &ClaudeUsageReport) {
        let mut ledger = self.lock();
        if ledger.record_sample(
            report.claude_home.as_ref(),
            report.windows,
            report.sampled_at,
        ) {
            self.publish(&ledger);
        }
    }

    fn record_refresh(
        &self,
        home: &ClaudeHome,
        refreshed: Result<(UsageWindows, AgentTime), UsageFailure>,
    ) {
        let mut ledger = self.lock();
        if ledger.record_refresh(home, refreshed) {
            self.publish(&ledger);
        }
    }

    /// Publishes a record, and wakes the publisher to wait for its next change instead.
    fn publish(&self, ledger: &ClaudeUsageLedger) {
        self.send_snapshot(ledger);
        self.0.recorded.notify_one();
    }

    fn send_snapshot(&self, ledger: &ClaudeUsageLedger) {
        let snapshot = ledger.snapshot_at(now());
        self.0.snapshot.send_if_modified(|previous| {
            let changed = *previous != snapshot;
            if changed {
                *previous = snapshot;
            }
            changed
        });
    }

    /// Refreshes each listed account and republishes as samples turn out of date, until
    /// cancelled.
    pub(crate) async fn run(self, cancellation: CancellationToken) {
        let refreshing = async {
            if let Some(client) = &self.0.client {
                let workers = self
                    .0
                    .listed
                    .iter()
                    .map(|account| self.refresh(client, account));
                futures_util::future::join_all(workers).await;
            }
            std::future::pending::<()>().await;
        };
        tokio::select! {
            () = cancellation.cancelled() => {}
            () = refreshing => {}
            () = self.republish() => {}
        }
    }

    async fn refresh(&self, client: &ConfiguredClaudeUsageClient, account: &ClaudeAccount) {
        let mut delay = CLAUDE_USAGE_REFRESH_INTERVAL;
        let mut failure_logged = None;
        loop {
            let fingerprint = client.credentials_fingerprint(account).await;
            let refreshed = refresh_claude_usage::execute(
                RefreshClaudeUsage {
                    account: account.clone(),
                    delay_previous: delay,
                },
                client,
            )
            .await;
            delay = refreshed.delay_next;
            log_failure_change(
                account,
                &mut failure_logged,
                refreshed.refreshed.as_ref().err(),
            );
            let refreshed_at = now();
            let waits_on_credentials = refreshed
                .refreshed
                .as_ref()
                .is_err_and(|error| error.waits_on_credentials);
            self.record_refresh(
                &account.home,
                refreshed
                    .refreshed
                    .map(|windows| (windows, refreshed_at))
                    .map_err(|error| UsageFailure {
                        reason: error.reason,
                        failed_at: refreshed_at,
                        retry_at: later(refreshed_at, delay),
                    }),
            );
            if waits_on_credentials {
                wait_for_credentials(client, account, delay, fingerprint).await;
            } else {
                tokio::time::sleep(delay).await;
            }
        }
    }

    async fn republish(&self) {
        loop {
            let next_change = self.lock().next_change_after(now());
            let wait = next_change.map(|change| {
                let micros = change.unix_micros().saturating_sub(now().unix_micros());
                Duration::from_micros(u64::try_from(micros).unwrap_or_default())
            });
            tokio::select! {
                () = self.0.recorded.notified() => continue,
                () = sleep_or_wait_forever(wait) => {}
            }
            self.send_snapshot(&self.lock());
        }
    }
}

async fn sleep_or_wait_forever(wait: Option<Duration>) {
    match wait {
        Some(wait) => tokio::time::sleep(wait).await,
        None => std::future::pending().await,
    }
}

/// Waits `delay` for the next refresh, or less once the stored login changes, which it checks
/// every [`CLAUDE_CREDENTIALS_CHECK_INTERVAL`].
async fn wait_for_credentials(
    client: &ConfiguredClaudeUsageClient,
    account: &ClaudeAccount,
    delay: Duration,
    fingerprint: Option<ClaudeCredentialsFingerprint>,
) {
    let deadline = tokio::time::Instant::now() + delay;
    let mut checks = tokio::time::interval_at(
        tokio::time::Instant::now() + CLAUDE_CREDENTIALS_CHECK_INTERVAL,
        CLAUDE_CREDENTIALS_CHECK_INTERVAL,
    );
    loop {
        tokio::select! {
            () = tokio::time::sleep_until(deadline) => return,
            _ = checks.tick() => {
                if client.credentials_fingerprint(account).await != fingerprint {
                    return;
                }
            }
        }
    }
}

/// Logs a failed refresh once, until usage recovers or fails differently, so the log tells why an
/// account shows no usage without repeating it every refresh.
fn log_failure_change(
    account: &ClaudeAccount,
    failure_logged: &mut Option<String>,
    error: Option<&ClaudeUsageRefreshError>,
) {
    let failure = error.map(|error| error.error.to_string());
    if failure == *failure_logged {
        return;
    }
    if let Some(failure) = &failure {
        tracing::warn!(account = %account.name, %failure, "refreshing Claude usage failed");
    } else {
        tracing::info!(account = %account.name, "Claude usage refreshed again");
    }
    *failure_logged = failure;
}
