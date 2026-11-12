//! Claude and Codex plan usage per account, from the server's usage feed.

use std::fmt::Write as _;

use mimux_models::{
    agents::AgentTime,
    claude_usage::{ClaudeUsage, ClaudeUsageSnapshot, UsageUnavailableReason, UsageWindow},
};
use mimux_wire::pb;

use crate::{ToolError, connection::Server, vocabulary};

pub(crate) async fn execute(server: &Server) -> Result<String, ToolError> {
    let connection = server.connect().await?;
    let feeds = connection.feeds().await?;
    let response = feeds
        .first::<pb::WatchUsageResponse>(
            "usage",
            pb::stream_open::Request::Usage(pb::WatchUsageRequest {}),
        )
        .await;
    feeds.close().await;
    let snapshot =
        ClaudeUsageSnapshot::try_from(response?).map_err(|source| ToolError::InvalidResponse {
            what: "usage",
            source,
        })?;
    Ok(render(&snapshot, vocabulary::now()))
}

/// `main claude: 5h 42% resets …; 7d 13% resets …`, one account per line.
fn render(snapshot: &ClaudeUsageSnapshot, now: AgentTime) -> String {
    let mut text = String::new();
    for account in &snapshot.accounts {
        let _ = write!(
            text,
            "{} {}: ",
            account.account.name,
            vocabulary::harness_name(account.account.harness)
        );
        match &account.usage {
            ClaudeUsage::Pending => text.push_str("pending"),
            ClaudeUsage::Unavailable(reason) => {
                let _ = write!(text, "unavailable: {}", reason_text(*reason));
            }
            ClaudeUsage::Sampled { windows, .. } => {
                let windows = [("5h", windows.five_hour), ("7d", windows.seven_day)]
                    .into_iter()
                    .filter_map(|(label, window)| Some(window_text(label, window?, now)))
                    .collect::<Vec<_>>();
                if windows.is_empty() {
                    text.push_str("no windows reported");
                } else {
                    text.push_str(&windows.join("; "));
                }
            }
        }
        text.push('\n');
    }
    if text.is_empty() {
        text.push_str("no accounts report usage\n");
    }
    text
}

/// A window past its reset reads as reset rather than at its former share.
fn window_text(label: &str, window: UsageWindow, now: AgentTime) -> String {
    let reset = window.resets_at.filter(|resets_at| *resets_at > now);
    let used = match (window.used, window.resets_at, reset) {
        (_, Some(_), None) => "reset".to_owned(),
        (Some(used), ..) => format!("{}%", used.whole()),
        (None, ..) => "unknown".to_owned(),
    };
    match reset {
        Some(resets_at) => format!(
            "{label} {used} resets {}",
            vocabulary::time_text(resets_at, now)
        ),
        None => format!("{label} {used}"),
    }
}

const fn reason_text(reason: UsageUnavailableReason) -> &'static str {
    match reason {
        UsageUnavailableReason::SignIn => "not signed in",
        UsageUnavailableReason::LoginExpired => "login expired",
        UsageUnavailableReason::Credentials => "login unreadable",
        UsageUnavailableReason::RateLimited => "rate limited",
        UsageUnavailableReason::Offline => "offline",
        UsageUnavailableReason::Failed => "failed",
        UsageUnavailableReason::OutOfDate => "out of date",
    }
}

#[cfg(test)]
mod tests {
    use mimux_models::{
        agents::{AgentHarness, ClaudeHome},
        claude_usage::{
            ClaudeAccount, ClaudeAccountName, ClaudeAccountUsage, UsagePercent, UsageWindows,
        },
    };

    use super::*;

    const HOUR_MICROS: i64 = 3_600_000_000;

    fn account(name: &str, harness: AgentHarness, usage: ClaudeUsage) -> ClaudeAccountUsage {
        ClaudeAccountUsage {
            account: ClaudeAccount {
                name: ClaudeAccountName::try_new(name.to_owned()).unwrap(),
                home: ClaudeHome::try_new(format!("/home/u/.{name}")).unwrap(),
                harness,
            },
            usage,
        }
    }

    #[test]
    fn accounts_show_each_window_with_its_reset() {
        let now = AgentTime::from_unix_micros(1_762_600_000_000_000);
        let at = |hours: i64| AgentTime::from_unix_micros(now.unix_micros() + hours * HOUR_MICROS);
        let window = |percent: f32, resets_at| UsageWindow {
            used: Some(UsagePercent::try_new(percent).unwrap()),
            resets_at: Some(resets_at),
        };
        let snapshot = ClaudeUsageSnapshot {
            accounts: vec![
                account(
                    "main",
                    AgentHarness::ClaudeCode,
                    ClaudeUsage::Sampled {
                        windows: UsageWindows {
                            five_hour: Some(window(41.6, at(2))),
                            seven_day: Some(window(13.0, at(-1))),
                        },
                        sampled_at: now,
                    },
                ),
                account(
                    "work",
                    AgentHarness::Codex,
                    ClaudeUsage::Unavailable(UsageUnavailableReason::LoginExpired),
                ),
                account("spare", AgentHarness::ClaudeCode, ClaudeUsage::Pending),
            ],
        };

        assert_eq!(
            render(&snapshot, now),
            "main claude: 5h 42% resets 2025-11-08 13:06 UTC (in 2h 0m); 7d reset\n\
             work codex: unavailable: login expired\n\
             spare claude: pending\n"
        );
        assert_eq!(
            render(&ClaudeUsageSnapshot::default(), now),
            "no accounts report usage\n"
        );
    }
}
