//! Reads each listed account's plan usage through the account's own harness program: `claude`
//! for a Claude account and `codex app-server` for a Codex account. Each answers with its own
//! login, which Mimux neither reads nor sends.

pub mod accounts;
mod claude_code;
mod codex_app_server;
mod json_lines_probe;

use std::path::Path;

use claude_code::ClaudeCodeProbe;
use codex_app_server::CodexAppServerProbe;
pub(crate) use json_lines_probe::find_executable;
use mimux_application::ports::{ClaudeUsageClient, ClaudeUsageFailure, ClaudeUsageFetchError};
use mimux_models::{
    agents::{AgentHarness, ClaudeHome},
    claude_usage::{ClaudeAccount, UsageWindows},
};

const DEFAULT_HOME_DIRECTORY_NAME: &str = ".claude";

/// The home Claude Code uses without `CLAUDE_CONFIG_DIR`.
#[must_use]
pub fn default_claude_home() -> Option<ClaudeHome> {
    default_home_in(&dirs::home_dir()?)
}

fn default_home_in(home_directory: &Path) -> Option<ClaudeHome> {
    let path = home_directory.join(DEFAULT_HOME_DIRECTORY_NAME);
    ClaudeHome::try_new(path.to_str()?.to_owned()).ok()
}

/// Reads usage through the installed `claude` and `codex`.
#[derive(Clone)]
pub struct ClaudeUsage {
    claude_code: Option<ClaudeCodeProbe>,
    codex: Option<CodexAppServerProbe>,
}

impl ClaudeUsage {
    /// Finds `claude` and `codex` on `PATH`, else where their installers put them, since a
    /// service's `PATH` may leave those out.
    #[must_use]
    pub fn find_installed() -> Self {
        let home_directory = dirs::home_dir();
        let path = std::env::var_os("PATH");
        Self {
            claude_code: ClaudeCodeProbe::find(path.as_deref(), home_directory.as_deref()),
            codex: CodexAppServerProbe::find(path.as_deref(), home_directory.as_deref()),
        }
    }
}

impl ClaudeUsageClient for ClaudeUsage {
    async fn fetch_usage(
        &self,
        account: &ClaudeAccount,
    ) -> Result<UsageWindows, ClaudeUsageFetchError> {
        match account.harness {
            AgentHarness::ClaudeCode => {
                let claude_code = self
                    .claude_code
                    .as_ref()
                    .ok_or_else(|| not_installed("claude"))?;
                claude_code.fetch_usage(&account.home).await
            }
            AgentHarness::Codex => {
                let codex = self.codex.as_ref().ok_or_else(|| not_installed("codex"))?;
                codex.fetch_usage(&account.home).await
            }
        }
    }
}

fn not_installed(executable_name: &str) -> ClaudeUsageFetchError {
    ClaudeUsageFetchError {
        failure: ClaudeUsageFailure::Failed,
        detail: anyhow::anyhow!("no `{executable_name}` is installed to read the account's usage"),
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "test setup and assertions")]
mod tests {
    use super::*;

    #[test]
    fn the_default_home_is_dot_claude_in_the_home_directory() {
        assert_eq!(
            default_home_in(Path::new("/home/ana")).map(|home| home.to_string()),
            Some("/home/ana/.claude".to_owned())
        );
    }
}
