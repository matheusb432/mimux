use std::time::Duration;

use mimux_models::claude_usage::{ClaudeAccount, UsageWindows};
use thiserror::Error;

/// Reads Claude accounts' plan usage.
pub trait ClaudeUsageClient: Send + Sync + 'static {
    /// The account's usage, read with its stored login or, once that has expired or is refused,
    /// through the account's own Claude Code, which renews the login as it runs.
    fn fetch_usage(
        &self,
        account: &ClaudeAccount,
    ) -> impl Future<Output = Result<UsageWindows, ClaudeUsageFetchError>> + Send;

    /// Tells one stored login from another without keeping it, or `None` while the account has
    /// none to read.
    fn credentials_fingerprint(
        &self,
        account: &ClaudeAccount,
    ) -> impl Future<Output = Option<ClaudeCredentialsFingerprint>> + Send;
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ClaudeCredentialsFingerprint(u64);

impl ClaudeCredentialsFingerprint {
    #[must_use]
    pub const fn new(hash: u64) -> Self {
        Self(hash)
    }
}

/// Why a fetch read no usage.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ClaudeUsageFailure {
    /// The account has no stored login, or the service refused it.
    SignIn,
    /// The stored login expired, and no Claude Code was found to renew it.
    LoginExpired,
    /// The stored login could not be read.
    Credentials,
    RateLimited {
        retry_after: Option<Duration>,
    },
    Offline,
    Failed,
    /// The account's Claude Code ran because the stored login could not read usage, and it
    /// could not either.
    Renewal(ClaudeRenewalFailure),
}

/// Why the account's Claude Code read no usage.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ClaudeRenewalFailure {
    /// It refused the request or has no plan usage for its login.
    SignIn,
    /// It could not start.
    LoginExpired,
    Failed,
}

#[derive(Debug, Error)]
#[error("{detail:#}")]
pub struct ClaudeUsageFetchError {
    pub failure: ClaudeUsageFailure,
    pub detail: anyhow::Error,
}
