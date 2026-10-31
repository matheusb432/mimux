use std::time::Duration;

use mimux_models::claude_usage::{ClaudeAccount, UsageUnavailableReason, UsageWindows};

use crate::ports::{
    ClaudeRenewalFailure, ClaudeUsageClient, ClaudeUsageFailure, ClaudeUsageFetchError,
};

pub const CLAUDE_USAGE_REFRESH_INTERVAL: Duration = Duration::from_mins(5);
/// How often a refresh held back by the credentials checks for new ones, which costs only a file
/// read.
pub const CLAUDE_CREDENTIALS_CHECK_INTERVAL: Duration = Duration::from_secs(15);
/// A server that starts before the network comes up shows usage within a minute of it.
const OFFLINE_RETRY_INTERVAL: Duration = Duration::from_mins(1);
const RATE_LIMITED_DELAY_MIN: Duration = Duration::from_mins(15);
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
    /// New credentials may lift the failure, so the wait should end once they appear.
    pub waits_on_credentials: bool,
    pub error: ClaudeUsageFetchError,
}

/// Refreshes one account's usage and decides when to refresh it again: rate limits and failures
/// the service causes back off, while being offline retries soon, since it asks nothing of the
/// service.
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
            waits_on_credentials: is_lifted_by_new_credentials(error.failure),
            error,
        }),
    }
}

fn unavailable_reason(failure: ClaudeUsageFailure) -> UsageUnavailableReason {
    match failure {
        ClaudeUsageFailure::SignIn | ClaudeUsageFailure::Renewal(ClaudeRenewalFailure::SignIn) => {
            UsageUnavailableReason::SignIn
        }
        ClaudeUsageFailure::LoginExpired
        | ClaudeUsageFailure::Renewal(ClaudeRenewalFailure::LoginExpired) => {
            UsageUnavailableReason::LoginExpired
        }
        ClaudeUsageFailure::Credentials => UsageUnavailableReason::Credentials,
        ClaudeUsageFailure::RateLimited { .. } => UsageUnavailableReason::RateLimited,
        ClaudeUsageFailure::Offline => UsageUnavailableReason::Offline,
        ClaudeUsageFailure::Failed | ClaudeUsageFailure::Renewal(ClaudeRenewalFailure::Failed) => {
            UsageUnavailableReason::Failed
        }
    }
}

/// A rate limit counts: the service starts limiting requests that carry a token it refuses.
fn is_lifted_by_new_credentials(failure: ClaudeUsageFailure) -> bool {
    !matches!(
        failure,
        ClaudeUsageFailure::Offline | ClaudeUsageFailure::Failed
    )
}

fn refresh_delay(failure: Option<ClaudeUsageFailure>, previous: Duration) -> Duration {
    match failure {
        None
        | Some(
            ClaudeUsageFailure::SignIn
            | ClaudeUsageFailure::LoginExpired
            | ClaudeUsageFailure::Credentials,
        ) => CLAUDE_USAGE_REFRESH_INTERVAL,
        // Each attempt starts Claude Code, so a login it cannot renew is asked about less often.
        Some(ClaudeUsageFailure::Renewal(_)) => previous
            .saturating_mul(2)
            .clamp(CLAUDE_USAGE_REFRESH_INTERVAL, BACKOFF_MAX),
        Some(ClaudeUsageFailure::RateLimited { retry_after }) => previous
            .saturating_mul(2)
            .clamp(RATE_LIMITED_DELAY_MIN, BACKOFF_MAX)
            .max(retry_after.unwrap_or_default()),
        Some(ClaudeUsageFailure::Offline) => OFFLINE_RETRY_INTERVAL,
        Some(ClaudeUsageFailure::Failed) => previous.saturating_mul(2).min(BACKOFF_MAX),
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
    use crate::{claude_usage::refresh_claude_usage, ports::ClaudeCredentialsFingerprint};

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

        fn credentials_fingerprint(
            &self,
            _account: &ClaudeAccount,
        ) -> impl Future<Output = Option<ClaudeCredentialsFingerprint>> {
            std::future::ready(None)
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

        fn credentials_fingerprint(
            &self,
            _account: &ClaudeAccount,
        ) -> impl Future<Output = Option<ClaudeCredentialsFingerprint>> {
            std::future::ready(None)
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
    async fn a_failed_renewal_still_asks_for_the_login_and_waits_on_new_credentials() {
        let refreshed = refresh_claude_usage::execute(
            query(CLAUDE_USAGE_REFRESH_INTERVAL),
            &StubClient(ClaudeUsageFailure::Renewal(ClaudeRenewalFailure::SignIn)),
        )
        .await;

        let error = refreshed.refreshed.unwrap_err();
        assert_eq!(error.reason, UsageUnavailableReason::SignIn);
        assert!(error.waits_on_credentials);
        assert_eq!(refreshed.delay_next, 2 * CLAUDE_USAGE_REFRESH_INTERVAL);
    }

    #[test]
    fn rate_limits_back_off_and_success_restores_normal_polling() {
        let limited = ClaudeUsageFailure::RateLimited { retry_after: None };
        assert_eq!(
            refresh_delay(Some(limited), CLAUDE_USAGE_REFRESH_INTERVAL),
            Duration::from_mins(15)
        );
        assert_eq!(refresh_delay(Some(limited), BACKOFF_MAX), BACKOFF_MAX);
        let limited = ClaudeUsageFailure::RateLimited {
            retry_after: Some(Duration::from_secs(7200)),
        };
        assert_eq!(
            refresh_delay(Some(limited), CLAUDE_USAGE_REFRESH_INTERVAL),
            Duration::from_secs(7200)
        );
        assert_eq!(
            refresh_delay(None, BACKOFF_MAX),
            CLAUDE_USAGE_REFRESH_INTERVAL
        );
    }

    #[test]
    fn being_offline_retries_within_a_minute_while_service_failures_back_off() {
        let offline = Some(ClaudeUsageFailure::Offline);
        let failing = Some(ClaudeUsageFailure::Failed);

        assert_eq!(
            refresh_delay(offline, CLAUDE_USAGE_REFRESH_INTERVAL),
            OFFLINE_RETRY_INTERVAL
        );
        assert_eq!(refresh_delay(offline, BACKOFF_MAX), OFFLINE_RETRY_INTERVAL);
        assert_eq!(
            refresh_delay(failing, CLAUDE_USAGE_REFRESH_INTERVAL),
            2 * CLAUDE_USAGE_REFRESH_INTERVAL
        );
        assert_eq!(refresh_delay(failing, BACKOFF_MAX), BACKOFF_MAX);
        assert_eq!(
            refresh_delay(
                Some(ClaudeUsageFailure::Renewal(ClaudeRenewalFailure::Failed)),
                BACKOFF_MAX
            ),
            BACKOFF_MAX
        );
    }

    #[test]
    fn only_failures_new_credentials_can_lift_end_a_wait_early() {
        for failure in [
            ClaudeUsageFailure::SignIn,
            ClaudeUsageFailure::LoginExpired,
            ClaudeUsageFailure::Credentials,
            ClaudeUsageFailure::RateLimited { retry_after: None },
            ClaudeUsageFailure::Renewal(ClaudeRenewalFailure::Failed),
        ] {
            assert!(is_lifted_by_new_credentials(failure), "{failure:?}");
        }
        for failure in [ClaudeUsageFailure::Offline, ClaudeUsageFailure::Failed] {
            assert!(!is_lifted_by_new_credentials(failure), "{failure:?}");
        }
    }
}
