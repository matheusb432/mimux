use mimux_models::{
    agents::{AgentTime, ClaudeHome},
    claude_usage::{
        ClaudeAccount, ClaudeAccountName, ClaudeAccountUsage, ClaudeUsage, ClaudeUsageSnapshot,
        UsagePercent, UsageUnavailableReason, UsageWindow, UsageWindows,
    },
};

use super::DecodeModelError;
use crate::pb;

/// The usage a status line read for the account of its session's Claude home.
#[derive(Clone, Debug, PartialEq)]
pub struct ClaudeUsageReport {
    /// Absent for the default home.
    pub claude_home: Option<ClaudeHome>,
    pub windows: UsageWindows,
    pub sampled_at: AgentTime,
}

fn claude_home(value: String, field: &'static str) -> Result<ClaudeHome, DecodeModelError> {
    ClaudeHome::try_new(value).map_err(|_| DecodeModelError::InvalidField(field))
}

impl From<&UsageWindow> for pb::ClaudeUsageWindow {
    fn from(window: &UsageWindow) -> Self {
        Self {
            used_percent: window.used.map(UsagePercent::get),
            resets_at_unix_micros: window.resets_at.map(AgentTime::unix_micros),
        }
    }
}

impl TryFrom<pb::ClaudeUsageWindow> for UsageWindow {
    type Error = DecodeModelError;

    fn try_from(window: pb::ClaudeUsageWindow) -> Result<Self, Self::Error> {
        Ok(Self {
            used: window
                .used_percent
                .map(UsagePercent::try_new)
                .transpose()
                .map_err(|_| DecodeModelError::InvalidField("used_percent"))?,
            resets_at: window
                .resets_at_unix_micros
                .map(AgentTime::from_unix_micros),
        })
    }
}

fn decode_windows(
    five_hour: Option<pb::ClaudeUsageWindow>,
    seven_day: Option<pb::ClaudeUsageWindow>,
) -> Result<UsageWindows, DecodeModelError> {
    Ok(UsageWindows {
        five_hour: five_hour.map(TryInto::try_into).transpose()?,
        seven_day: seven_day.map(TryInto::try_into).transpose()?,
    })
}

impl From<&ClaudeUsageReport> for pb::ReportClaudeUsageRequest {
    fn from(report: &ClaudeUsageReport) -> Self {
        Self {
            claude_home: report.claude_home.as_ref().map(ToString::to_string),
            sampled_at_unix_micros: report.sampled_at.unix_micros(),
            five_hour: report.windows.five_hour.as_ref().map(Into::into),
            seven_day: report.windows.seven_day.as_ref().map(Into::into),
        }
    }
}

impl TryFrom<pb::ReportClaudeUsageRequest> for ClaudeUsageReport {
    type Error = DecodeModelError;

    fn try_from(request: pb::ReportClaudeUsageRequest) -> Result<Self, Self::Error> {
        Ok(Self {
            claude_home: request
                .claude_home
                .map(|home| claude_home(home, "claude_home"))
                .transpose()?,
            windows: decode_windows(request.five_hour, request.seven_day)?,
            sampled_at: AgentTime::from_unix_micros(request.sampled_at_unix_micros),
        })
    }
}

impl From<UsageUnavailableReason> for pb::ClaudeUsageUnavailableReason {
    fn from(reason: UsageUnavailableReason) -> Self {
        match reason {
            UsageUnavailableReason::SignIn => Self::SignIn,
            UsageUnavailableReason::LoginExpired => Self::LoginExpired,
            UsageUnavailableReason::Credentials => Self::Credentials,
            UsageUnavailableReason::RateLimited => Self::RateLimited,
            UsageUnavailableReason::Offline => Self::Offline,
            UsageUnavailableReason::Failed => Self::Failed,
            UsageUnavailableReason::OutOfDate => Self::OutOfDate,
        }
    }
}

/// A reason a newer server added reads as failed.
fn decode_reason(reason: i32) -> UsageUnavailableReason {
    match pb::ClaudeUsageUnavailableReason::try_from(reason) {
        Ok(pb::ClaudeUsageUnavailableReason::SignIn) => UsageUnavailableReason::SignIn,
        Ok(pb::ClaudeUsageUnavailableReason::LoginExpired) => UsageUnavailableReason::LoginExpired,
        Ok(pb::ClaudeUsageUnavailableReason::Credentials) => UsageUnavailableReason::Credentials,
        Ok(pb::ClaudeUsageUnavailableReason::RateLimited) => UsageUnavailableReason::RateLimited,
        Ok(pb::ClaudeUsageUnavailableReason::Offline) => UsageUnavailableReason::Offline,
        Ok(pb::ClaudeUsageUnavailableReason::OutOfDate) => UsageUnavailableReason::OutOfDate,
        Ok(
            pb::ClaudeUsageUnavailableReason::Failed
            | pb::ClaudeUsageUnavailableReason::Unspecified,
        )
        | Err(_) => UsageUnavailableReason::Failed,
    }
}

impl From<&ClaudeUsageSnapshot> for pb::WatchUsageResponse {
    fn from(snapshot: &ClaudeUsageSnapshot) -> Self {
        use pb::claude_account_usage::Usage;

        Self {
            accounts: snapshot
                .accounts
                .iter()
                .map(|account| pb::ClaudeAccountUsage {
                    name: account.account.name.to_string(),
                    claude_home: account.account.home.to_string(),
                    harness: super::agents::encode_harness(account.account.harness),
                    usage: match &account.usage {
                        ClaudeUsage::Pending => None,
                        ClaudeUsage::Sampled {
                            windows,
                            sampled_at,
                        } => Some(Usage::Sampled(pb::ClaudeUsageSample {
                            sampled_at_unix_micros: sampled_at.unix_micros(),
                            five_hour: windows.five_hour.as_ref().map(Into::into),
                            seven_day: windows.seven_day.as_ref().map(Into::into),
                        })),
                        ClaudeUsage::Unavailable(reason) => Some(Usage::Unavailable(
                            pb::ClaudeUsageUnavailableReason::from(*reason).into(),
                        )),
                    },
                })
                .collect(),
            accounts_shown: None,
        }
    }
}

impl TryFrom<pb::WatchUsageResponse> for ClaudeUsageSnapshot {
    type Error = DecodeModelError;

    fn try_from(response: pb::WatchUsageResponse) -> Result<Self, Self::Error> {
        use pb::claude_account_usage::Usage;

        let accounts = response
            .accounts
            .into_iter()
            .map(|account| {
                Ok(ClaudeAccountUsage {
                    account: ClaudeAccount {
                        name: ClaudeAccountName::try_new(account.name)
                            .map_err(|_| DecodeModelError::InvalidField("accounts.name"))?,
                        home: claude_home(account.claude_home, "accounts.claude_home")?,
                        harness: super::agents::decode_harness(account.harness),
                    },
                    usage: match account.usage {
                        None => ClaudeUsage::Pending,
                        Some(Usage::Sampled(sample)) => ClaudeUsage::Sampled {
                            windows: decode_windows(sample.five_hour, sample.seven_day)?,
                            sampled_at: AgentTime::from_unix_micros(sample.sampled_at_unix_micros),
                        },
                        Some(Usage::Unavailable(reason)) => {
                            ClaudeUsage::Unavailable(decode_reason(reason))
                        }
                    },
                })
            })
            .collect::<Result<_, DecodeModelError>>()?;
        Ok(Self { accounts })
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "test setup and assertions")]
mod tests {
    use mimux_models::agents::AgentHarness;

    use super::*;

    fn home(path: &str) -> ClaudeHome {
        ClaudeHome::try_new(path.to_owned()).unwrap()
    }

    fn windows() -> UsageWindows {
        UsageWindows {
            five_hour: Some(UsageWindow {
                used: Some(UsagePercent::try_new(62.5).unwrap()),
                resets_at: Some(AgentTime::from_unix_micros(1_791_534_000_000_000)),
            }),
            seven_day: Some(UsageWindow {
                used: None,
                resets_at: None,
            }),
        }
    }

    #[test]
    fn a_status_line_report_round_trips() {
        for claude_home in [None, Some(home("/home/ana/.claude-alt"))] {
            let report = ClaudeUsageReport {
                claude_home,
                windows: windows(),
                sampled_at: AgentTime::from_unix_micros(7),
            };
            let encoded = pb::ReportClaudeUsageRequest::from(&report);
            assert_eq!(ClaudeUsageReport::try_from(encoded).unwrap(), report);
        }
        let relative = pb::ReportClaudeUsageRequest {
            claude_home: Some(".claude".to_owned()),
            ..pb::ReportClaudeUsageRequest::default()
        };
        assert!(ClaudeUsageReport::try_from(relative).is_err());
    }

    #[test]
    fn a_snapshot_round_trips_every_account_state() {
        let account = |name: &str, path: &str| ClaudeAccount {
            name: ClaudeAccountName::try_new(name.to_owned()).unwrap(),
            home: home(path),
            harness: AgentHarness::ClaudeCode,
        };
        let snapshot = ClaudeUsageSnapshot {
            accounts: vec![
                ClaudeAccountUsage {
                    account: account("main", "/home/ana/.claude"),
                    usage: ClaudeUsage::Sampled {
                        windows: windows(),
                        sampled_at: AgentTime::from_unix_micros(7),
                    },
                },
                ClaudeAccountUsage {
                    account: account("alt", "/home/ana/.claude-alt"),
                    usage: ClaudeUsage::Unavailable(UsageUnavailableReason::OutOfDate),
                },
                ClaudeAccountUsage {
                    account: account("work", "/home/ana/.claude-work"),
                    usage: ClaudeUsage::Pending,
                },
                ClaudeAccountUsage {
                    account: ClaudeAccount {
                        harness: AgentHarness::Codex,
                        ..account("codex", "/home/ana/.codex")
                    },
                    usage: ClaudeUsage::Pending,
                },
            ],
        };

        let encoded = pb::WatchUsageResponse::from(&snapshot);
        assert_eq!(ClaudeUsageSnapshot::try_from(encoded).unwrap(), snapshot);
    }

    #[test]
    fn a_reason_or_harness_this_version_does_not_know_reads_as_failed_or_claude() {
        use pb::claude_account_usage::Usage;

        let response = pb::WatchUsageResponse {
            accounts: vec![pb::ClaudeAccountUsage {
                name: "main".to_owned(),
                claude_home: "/home/ana/.claude".to_owned(),
                harness: 99,
                usage: Some(Usage::Unavailable(99)),
            }],
            accounts_shown: None,
        };

        let account = &ClaudeUsageSnapshot::try_from(response).unwrap().accounts[0];
        assert_eq!(
            account.usage,
            ClaudeUsage::Unavailable(UsageUnavailableReason::Failed)
        );
        assert_eq!(account.account.harness, AgentHarness::ClaudeCode);
    }
}
