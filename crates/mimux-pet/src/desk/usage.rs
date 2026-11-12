pub(super) mod accounts_shown;
pub(super) mod widget;

use std::time::{SystemTime, UNIX_EPOCH};

use mimux_models::{
    agents::AgentTime,
    claude_usage::{
        ClaudeUsage, ClaudeUsageSnapshot, UsageUnavailableReason, UsageWindow, UsageWindows,
    },
};
use serde::{Deserialize, Serialize};

use crate::accounts::Account;

const NEARLY_SPENT_PERCENT_MIN: u8 = 90;
/// Before the server's first usage, and before an account's first sample.
const LOADING_USAGE: &str = "Loading usage";
const NO_USAGE: &str = "No Claude usage reported yet";
const SERVER_LOST: &str = "Mimux's server is not running";

/// The server's latest usage and connection state.
#[derive(Default)]
pub(super) struct UsageMonitor {
    latest: Option<ClaudeUsageSnapshot>,
    is_server_lost: bool,
}

impl UsageMonitor {
    pub(super) fn start() -> Self {
        Self::default()
    }

    pub(super) fn poll(&mut self, usage: Option<&ClaudeUsageSnapshot>, is_server_lost: bool) {
        self.is_server_lost = is_server_lost;
        if let Some(usage) = usage
            && self.latest.as_ref() != Some(usage)
        {
            self.latest = Some(usage.clone());
        }
    }

    pub(super) fn view(&self, now: SystemTime) -> TrackedUsage {
        if self.is_server_lost {
            return TrackedUsage::LOST;
        }
        TrackedUsage::from_server(self.latest.as_ref(), now)
    }
}

/// The share of a usage window used, in percent from 0 to 100.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize, Serialize)]
#[serde(try_from = "f32", into = "f32")]
pub struct Utilization(f32);

impl Utilization {
    /// The share used in whole percent, as its label shows it.
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a utilization is a finite percentage from 0 to 100"
    )]
    fn percent_rounded(self) -> u8 {
        self.0.round() as u8
    }

    /// The share used as the widget prints it, such as `62%`.
    pub fn label(self) -> String {
        format!("{}%", self.percent_rounded())
    }

    /// Nearly spent from 90 % as labeled, so every window labeled 90% or more is marked.
    pub fn is_nearly_spent(self) -> bool {
        self.percent_rounded() >= NEARLY_SPENT_PERCENT_MIN
    }

    /// The share used, from 0 to 1.
    pub fn share(self) -> f32 {
        self.0 / 100.0
    }

    pub fn meter_cells_filled(self) -> u8 {
        meter_cells_filled(self.share())
    }
}

/// A window used past its limit shows as full rather than blanking both windows.
impl TryFrom<f32> for Utilization {
    type Error = &'static str;

    fn try_from(value: f32) -> Result<Self, Self::Error> {
        if value.is_finite() && value >= 0.0 {
            Ok(Self(value.min(100.0)))
        } else {
            Err("usage must be a finite, non-negative percentage")
        }
    }
}

impl From<Utilization> for f32 {
    fn from(utilization: Utilization) -> Self {
        utilization.0
    }
}

fn unavailable_label(reason: UsageUnavailableReason) -> &'static str {
    match reason {
        UsageUnavailableReason::SignIn => "Open Claude Code to sign in",
        UsageUnavailableReason::LoginExpired => "Open Claude Code to renew the login",
        UsageUnavailableReason::Credentials => "Check the Claude Code sign-in",
        UsageUnavailableReason::RateLimited => "Usage rate limited, retrying",
        UsageUnavailableReason::Offline => "Offline, retrying",
        UsageUnavailableReason::Failed => "Usage unavailable",
        UsageUnavailableReason::OutOfDate => "—",
    }
}

/// Every tracked account's usage as the widget draws it, in the order
/// the account list gives, or why none can be read.
#[derive(Clone, Debug, PartialEq)]
pub enum TrackedUsage {
    Unavailable(&'static str),
    Accounts(Vec<AccountUsage>),
}

/// One tracked account's usage as drawn.
#[derive(Clone, Debug, PartialEq)]
pub struct AccountUsage {
    pub account: Account,
    pub view: UsageView,
}

impl TrackedUsage {
    /// What the server's `usage` reads at `now`: still loading before its first snapshot, which a
    /// lost server never sends.
    pub fn from_server(usage: Option<&ClaudeUsageSnapshot>, now: SystemTime) -> Self {
        let Some(usage) = usage else {
            return Self::Unavailable(LOADING_USAGE);
        };
        let now = agent_time(now);
        let accounts: Vec<AccountUsage> = usage
            .accounts
            .iter()
            .map(|account| AccountUsage {
                account: Account::from_server(&account.account),
                view: UsageView::from_server(&account.usage, now),
            })
            .collect();
        if accounts.is_empty() {
            Self::Unavailable(NO_USAGE)
        } else {
            Self::Accounts(accounts)
        }
    }

    /// While the server is down there is no usage to show.
    pub const LOST: Self = Self::Unavailable(SERVER_LOST);

    pub fn accounts(&self) -> &[AccountUsage] {
        match self {
            Self::Unavailable(_) => &[],
            Self::Accounts(accounts) => accounts,
        }
    }

    /// Whether each account's usage needs its name beside it: only while several are tracked.
    pub fn is_named(&self) -> bool {
        self.accounts().len() > 1
    }
}

/// One account's usage as the widget draws it.
#[derive(Clone, Debug, PartialEq)]
pub enum UsageView {
    /// Why there is no usage to draw.
    Unavailable(&'static str),
    Windows {
        five_hour: WindowView,
        seven_day: WindowView,
    },
}

impl UsageView {
    fn from_server(usage: &ClaudeUsage, now: AgentTime) -> Self {
        match usage {
            ClaudeUsage::Pending => Self::Unavailable(LOADING_USAGE),
            ClaudeUsage::Unavailable(reason) => Self::Unavailable(unavailable_label(*reason)),
            ClaudeUsage::Sampled { windows, .. } => {
                let UsageWindows {
                    five_hour,
                    seven_day,
                } = *windows;
                Self::Windows {
                    five_hour: WindowView::from_server(five_hour, now),
                    seven_day: WindowView::from_server(seven_day, now),
                }
            }
        }
    }
}

/// One usage window as drawn.
#[derive(Clone, Debug, PartialEq)]
pub enum WindowView {
    /// The service did not report how much of the window is used.
    Unknown,
    /// The window has just reset and the next refresh will report the new one.
    Updating,
    Sampled {
        used: Utilization,
        /// How long until the window resets, such as `1d 6h`, when known.
        resets_in: Option<String>,
    },
}

impl WindowView {
    fn from_server(window: Option<UsageWindow>, now: AgentTime) -> Self {
        let Some(window) = window else {
            return Self::Unknown;
        };
        if window.resets_at.is_some_and(|reset| reset <= now) {
            return Self::Updating;
        }
        match window
            .used
            .and_then(|used| Utilization::try_from(used.get()).ok())
        {
            Some(used) => Self::Sampled {
                used,
                resets_in: window.resets_at.map(|reset| {
                    reset_countdown((reset.unix_micros() - now.unix_micros()) / 1_000_000)
                }),
            },
            None => Self::Unknown,
        }
    }
}

fn agent_time(time: SystemTime) -> AgentTime {
    let micros = time.duration_since(UNIX_EPOCH).map_or(0, |elapsed| {
        i64::try_from(elapsed.as_micros()).unwrap_or(i64::MAX)
    });
    AgentTime::from_unix_micros(micros)
}

fn reset_countdown(seconds: i64) -> String {
    let minutes = (seconds.max(1) + 59) / 60;
    if minutes >= 24 * 60 {
        format!("{}d {}h", minutes / (24 * 60), minutes / 60 % 24)
    } else if minutes >= 60 {
        format!("{}h {}m", minutes / 60, minutes % 60)
    } else {
        format!("{minutes}m")
    }
}

fn meter_cells_filled(share: f32) -> u8 {
    let share = if share.is_nan() {
        0.0
    } else {
        share.clamp(0.0, 1.0)
    };
    let cells = (share * 10.0).round();
    (0..=10)
        .find(|count| f32::from(*count) >= cells)
        .unwrap_or(10)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expired_usage_has_a_compact_placeholder() {
        assert_eq!(
            UsageView::from_server(
                &ClaudeUsage::Unavailable(UsageUnavailableReason::OutOfDate),
                AgentTime::from_unix_micros(0),
            ),
            UsageView::Unavailable("—"),
        );
    }
}
