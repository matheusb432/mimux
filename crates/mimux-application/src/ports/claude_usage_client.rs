use mimux_models::claude_usage::{ClaudeAccount, UsageWindows};
use thiserror::Error;

/// Reads Claude and Codex accounts' plan usage.
pub trait ClaudeUsageClient: Send + Sync + 'static {
    /// The account's usage, as the account's own harness program reports it with its own login.
    fn fetch_usage(
        &self,
        account: &ClaudeAccount,
    ) -> impl Future<Output = Result<UsageWindows, ClaudeUsageFetchError>> + Send;
}

/// Why a fetch read no usage.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ClaudeUsageFailure {
    /// The account's program has no login, or its login has no plan usage.
    SignIn,
    /// The program is missing, could not start, refused the request, gave no answer in time, or
    /// answered something unreadable.
    Failed,
    /// The account's Claude Code does not support the usage request, as after an update that
    /// dropped it.
    Unsupported,
}

#[derive(Debug, Error)]
#[error("{detail:#}")]
pub struct ClaudeUsageFetchError {
    pub failure: ClaudeUsageFailure,
    pub detail: anyhow::Error,
}
