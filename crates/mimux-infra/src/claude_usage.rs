//! once a login has expired or is refused, through the account's own Claude Code; and Codex
//! accounts' through their own `codex app-server`.

pub mod accounts;
mod claude_code;
mod codex_app_server;
mod json_lines_probe;

pub(crate) use json_lines_probe::find_executable;

use std::path::{Path, PathBuf};

use claude_code::ClaudeCodeProbe;
use codex_app_server::CodexAppServerProbe;
use mimux_application::ports::{
    ClaudeCredentialsFingerprint, ClaudeUsageClient, ClaudeUsageFailure, ClaudeUsageFetchError,
};
use mimux_models::{
    agents::{AgentHarness, AgentTime, ClaudeHome},
    claude_usage::{ClaudeAccount, UsagePercent, UsageWindow, UsageWindows},
};
use serde::Deserialize;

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

/// Reads usage through the network and the installed `claude` and `codex`.
#[derive(Clone)]
pub struct ClaudeUsage {
    claude_code: Option<ClaudeCodeProbe>,
    codex: Option<CodexAppServerProbe>,
}

impl ClaudeUsage {
    /// Finds `claude` and `codex` on `PATH`, else where their installers put them, since a
    /// service's `PATH` may leave those out.
    pub fn new() -> anyhow::Result<Self> {
        let home_directory = dirs::home_dir();
        let path = std::env::var_os("PATH");
        Ok(Self {
            claude_code: ClaudeCodeProbe::find(path.as_deref(), home_directory.as_deref()),
            codex: CodexAppServerProbe::find(path.as_deref(), home_directory.as_deref()),
        })
    }
}

impl ClaudeUsageClient for ClaudeUsage {
    /// An expired token is never sent: the service refuses it and soon rate limits the requests.
    async fn fetch_usage(
        &self,
        account: &ClaudeAccount,
    ) -> Result<UsageWindows, ClaudeUsageFetchError> {
        if account.harness == AgentHarness::Codex {
            let codex = self.codex.as_ref().ok_or_else(|| ClaudeUsageFetchError {
                failure: ClaudeUsageFailure::Failed,
                detail: anyhow::anyhow!("no `codex` is installed to read the account's usage"),
            })?;
            return codex.fetch_usage(&account.home).await;
        }
        let direct = async {
                .await?
                .unexpired(now())?;
            self.endpoint.fetch(&token).await
        }
        .await;
        match (direct, &self.claude_code) {
            (Ok(windows), _) => Ok(windows),
            (Err(direct), Some(claude_code)) if direct.is_renewable => {
                claude_code.fetch_usage(&account.home).await
            }
            (Err(direct), _) => Err(direct.error),
        }
    }

    async fn credentials_fingerprint(
        &self,
        account: &ClaudeAccount,
    ) -> Option<ClaudeCredentialsFingerprint> {
        if account.harness == AgentHarness::Codex {
            return codex_app_server::credentials_fingerprint(&account.home).await;
        }
            .await
            .ok()
            .map(|login| login.fingerprint())
    }
}

/// Why the stored login read no usage, and whether the account's Claude Code may read it
/// instead: it renews a login whose token expired or was refused.
struct DirectError {
    error: ClaudeUsageFetchError,
    is_renewable: bool,
}

impl DirectError {
    fn new(failure: ClaudeUsageFailure, detail: anyhow::Error) -> Self {
        Self {
            error: ClaudeUsageFetchError { failure, detail },
            is_renewable: false,
        }
    }

    fn renewable(failure: ClaudeUsageFailure, detail: anyhow::Error) -> Self {
        Self {
            is_renewable: true,
            ..Self::new(failure, detail)
        }
    }
}

}

fn now() -> AgentTime {
    let micros = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| {
            i64::try_from(elapsed.as_micros()).unwrap_or(i64::MAX)
        });
    AgentTime::from_unix_micros(micros)
}

/// The usage both the endpoint and Claude Code's `get_usage` answer with.
#[derive(Debug, Deserialize)]
struct UsageResponse {
    five_hour: Option<WindowResponse>,
    seven_day: Option<WindowResponse>,
}

#[derive(Debug, Deserialize)]
struct WindowResponse {
    utilization: Option<f32>,
    resets_at: Option<String>,
}

impl UsageResponse {
    fn windows(self) -> anyhow::Result<UsageWindows> {
        Ok(UsageWindows {
            five_hour: self.five_hour.map(WindowResponse::window).transpose()?,
            seven_day: self.seven_day.map(WindowResponse::window).transpose()?,
        })
    }
}

impl WindowResponse {
    fn window(self) -> anyhow::Result<UsageWindow> {
        let resets_at = self
            .resets_at
            .map(|text| -> anyhow::Result<AgentTime> {
                let timestamp: jiff::Timestamp = text.parse()?;
                Ok(AgentTime::from_unix_micros(
                    timestamp.as_microsecond().max(0),
                ))
            })
            .transpose()?;
        Ok(UsageWindow {
            used: self.utilization.map(UsagePercent::try_new).transpose()?,
            resets_at,
        })
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "test setup and assertions")]
mod tests {
    use super::*;

    fn windows(text: &str) -> anyhow::Result<UsageWindows> {
        serde_json::from_str::<UsageResponse>(text)?.windows()
    }

    #[test]
    fn a_response_maps_both_windows_and_their_resets() {
        let windows = windows(
            r#"{"five_hour":{"utilization":25.0,"resets_at":"2026-10-09T03:20:00-03:00"},
                "seven_day":{"utilization":101.5,"resets_at":"2026-10-27T00:00:00.148174+00:00"},
                "seven_day_sonnet":null,"extra_usage":{"is_enabled":false}}"#,
        )
        .unwrap();

        let five_hour = windows.five_hour.unwrap();
        assert_eq!(five_hour.used.map(UsagePercent::get), Some(25.0));
        assert_eq!(
            five_hour.resets_at.map(AgentTime::unix_micros),
            Some(1_791_526_800_000_000),
            "2026-10-09T06:20:00Z"
        );
        let seven_day = windows.seven_day.unwrap();
        assert_eq!(seven_day.used.map(UsagePercent::get), Some(100.0));
        assert_eq!(
            seven_day.resets_at.map(AgentTime::unix_micros),
            Some(1_793_059_200_148_174)
        );
    }

    #[test]
    fn missing_windows_and_shares_stay_unknown_and_invalid_ones_fail() {
        let unknown = windows(r#"{"five_hour":{"utilization":null,"resets_at":null}}"#).unwrap();
        assert_eq!(
            unknown.five_hour,
            Some(UsageWindow {
                used: None,
                resets_at: None
            })
        );
        assert_eq!(unknown.seven_day, None);
        for text in [
            r#"{"five_hour":{"utilization":-1}}"#,
            r#"{"five_hour":{"utilization":"25"}}"#,
            r#"{"five_hour":{"utilization":1,"resets_at":"tomorrow"}}"#,
        ] {
            assert!(windows(text).is_err(), "{text}");
        }
    }

    #[test]
    fn the_default_home_is_dot_claude_in_the_home_directory() {
        assert_eq!(
            default_home_in(Path::new("/home/ana")).map(|home| home.to_string()),
            Some("/home/ana/.claude".to_owned())
        );
    }
}
