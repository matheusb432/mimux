use std::time::Duration;

use mimux_models::claude_usage::{ClaudeAccount, UsageUnavailableReason, UsageWindows};

use crate::ports::{ClaudeUsageClient, ClaudeUsageFailure, ClaudeUsageFetchError};

pub const CLAUDE_USAGE_REFRESH_INTERVAL: Duration = Duration::from_mins(5);
const BACKOFF_MAX: Duration = Duration::from_hours(1);

#[derive(Debug)]
pub struct RefreshClaudeUsage {
    pub account: ClaudeAccount,
    /// The wait before this refresh, [`CLAUDE_USAGE_REFRESH_INTERVAL`] for the first.
    pub delay_previous: Duration,
}

#[derive(Debug)]
pub struct ClaudeUsageRefreshed {
    pub refreshed: Result<UsageWindows, ClaudeUsageRefreshError>,
    /// How long to wait before the next refresh.
    pub delay_next: Duration,
}

#[derive(Debug)]
pub struct ClaudeUsageRefreshError {
    pub reason: UsageUnavailableReason,
    pub error: ClaudeUsageFetchError,
}

/// Refreshes one account's usage and decides when to refresh it again: an account that needs a
/// login is asked again at the usual interval, so usage shows soon after it signs in, while a
/// failure backs off, since each refresh starts the account's program.
#[cqrsy::query]
pub async fn execute(
    query: RefreshClaudeUsage,
    client: &impl ClaudeUsageClient,
) -> ClaudeUsageRefreshed {
    let fetched = client.fetch_usage(&query.account).await;
    let failure = fetched.as_ref().err().map(|error| error.failure);
    ClaudeUsageRefreshed {
        delay_next: refresh_delay(failure, query.delay_previous),
        refreshed: fetched.map_err(|error| ClaudeUsageRefreshError {
            reason: unavailable_reason(error.failure),
            error,
        }),
    }
}

fn unavailable_reason(failure: ClaudeUsageFailure) -> UsageUnavailableReason {
    match failure {
        ClaudeUsageFailure::SignIn => UsageUnavailableReason::SignIn,
        ClaudeUsageFailure::Failed => UsageUnavailableReason::Failed,
        ClaudeUsageFailure::Unsupported => UsageUnavailableReason::Unsupported,
    }
}

fn refresh_delay(failure: Option<ClaudeUsageFailure>, previous: Duration) -> Duration {
    match failure {
        None | Some(ClaudeUsageFailure::SignIn) => CLAUDE_USAGE_REFRESH_INTERVAL,
        Some(ClaudeUsageFailure::Failed | ClaudeUsageFailure::Unsupported) => {
            previous.saturating_mul(2).min(BACKOFF_MAX)
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "test setup and assertions")]
mod tests {
    use mimux_models::{
        agents::ClaudeHome,
        claude_usage::{ClaudeAccountName, UsagePercent, UsageWindow},
    };

    use super::*;
    use crate::claude_usage::refresh_claude_usage;

    struct StubClient(ClaudeUsageFailure);

    impl ClaudeUsageClient for StubClient {
        fn fetch_usage(
            &self,
            _account: &ClaudeAccount,
        ) -> impl Future<Output = Result<UsageWindows, ClaudeUsageFetchError>> {
            std::future::ready(Err(ClaudeUsageFetchError {
                failure: self.0,
                detail: anyhow::anyhow!("stubbed"),
            }))
        }
    }

    struct SampledClient;

    impl ClaudeUsageClient for SampledClient {
        fn fetch_usage(
            &self,
            _account: &ClaudeAccount,
        ) -> impl Future<Output = Result<UsageWindows, ClaudeUsageFetchError>> {
            std::future::ready(Ok(UsageWindows {
                five_hour: Some(UsageWindow {
                    used: Some(UsagePercent::try_new(25.0).unwrap()),
                    resets_at: None,
                }),
                seven_day: None,
            }))
        }
    }

    fn query(delay_previous: Duration) -> RefreshClaudeUsage {
        RefreshClaudeUsage {
            account: ClaudeAccount {
                name: ClaudeAccountName::try_new("main".to_owned()).unwrap(),
                home: ClaudeHome::try_new("/home/ana/.claude".to_owned()).unwrap(),
                harness: mimux_models::agents::AgentHarness::ClaudeCode,
            },
            delay_previous,
        }
    }

    #[tokio::test]
    async fn a_refresh_reads_usage_and_waits_the_usual_interval() {
        let refreshed = refresh_claude_usage::execute(query(BACKOFF_MAX), &SampledClient).await;

        assert!(refreshed.refreshed.is_ok());
        assert_eq!(refreshed.delay_next, CLAUDE_USAGE_REFRESH_INTERVAL);
    }

    #[tokio::test]
    async fn an_account_without_a_login_asks_for_one_and_is_asked_again_at_the_usual_interval() {
        let refreshed = refresh_claude_usage::execute(
            query(BACKOFF_MAX),
            &StubClient(ClaudeUsageFailure::SignIn),
        )
        .await;

        assert_eq!(
            refreshed.refreshed.unwrap_err().reason,
            UsageUnavailableReason::SignIn
        );
        assert_eq!(refreshed.delay_next, CLAUDE_USAGE_REFRESH_INTERVAL);
    }

    #[tokio::test]
    async fn failures_back_off_up_to_an_hour() {
        let failing = StubClient(ClaudeUsageFailure::Failed);

        let refreshed =
            refresh_claude_usage::execute(query(CLAUDE_USAGE_REFRESH_INTERVAL), &failing).await;
        assert_eq!(
            refreshed.refreshed.unwrap_err().reason,
            UsageUnavailableReason::Failed
        );
        assert_eq!(refreshed.delay_next, 2 * CLAUDE_USAGE_REFRESH_INTERVAL);
        let refreshed = refresh_claude_usage::execute(query(BACKOFF_MAX), &failing).await;
        assert_eq!(refreshed.delay_next, BACKOFF_MAX);
    }

    #[tokio::test]
    async fn a_claude_code_without_the_usage_request_says_so_and_backs_off() {
        let refreshed = refresh_claude_usage::execute(
            query(CLAUDE_USAGE_REFRESH_INTERVAL),
            &StubClient(ClaudeUsageFailure::Unsupported),
        )
        .await;

        assert_eq!(
            refreshed.refreshed.unwrap_err().reason,
            UsageUnavailableReason::Unsupported
        );
        assert_eq!(refreshed.delay_next, 2 * CLAUDE_USAGE_REFRESH_INTERVAL);
    }
}
