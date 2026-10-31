//! Claude accounts' plan usage: how much of each limit window is used and when it resets.

mod ledger;

use std::fmt;

pub use ledger::{CLAUDE_ACCOUNTS_REPORTED_MAX, ClaudeUsageLedger, UsageFailure};
use thiserror::Error;

use crate::agents::{AgentHarness, AgentTime, ClaudeHome};

/// Bounds the accounts `[usage] accounts` lists.
pub const CLAUDE_ACCOUNTS_LISTED_MAX: usize = 4;
/// A window used this much or more reads as close to its limit.
const USAGE_PERCENT_HIGH: f32 = 80.0;
const DEFAULT_HOME_ACCOUNT_NAME: &str = "main";
const FALLBACK_ACCOUNT_NAME: &str = "account";

/// What clients call an account: short, so a row stays narrow.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct ClaudeAccountName(String);

impl ClaudeAccountName {
    pub const CHARS_MAX: usize = 12;

    pub fn try_new(value: String) -> Result<Self, ClaudeAccountNameError> {
        let is_name = value.len() <= Self::CHARS_MAX
            && value.starts_with(|first: char| first.is_ascii_alphanumeric())
            && value.chars().all(is_name_character);
        if is_name {
            Ok(Self(value))
        } else {
            Err(ClaudeAccountNameError)
        }
    }

    /// What an account no list names goes by: `main` for the default home, else its directory
    /// without the leading dot, such as `claude-alt`.
    #[must_use]
    pub fn from_home(home: &ClaudeHome, is_default: bool) -> Self {
        if is_default {
            return Self(DEFAULT_HOME_ACCOUNT_NAME.to_owned());
        }
        let directory = home.as_ref().rsplit('/').next().unwrap_or_default();
        let name: String = directory
            .trim_start_matches(|character: char| !character.is_ascii_alphanumeric())
            .chars()
            .filter(|character| is_name_character(*character))
            .take(Self::CHARS_MAX)
            .collect();
        Self::try_new(name).unwrap_or_else(|_| Self(FALLBACK_ACCOUNT_NAME.to_owned()))
    }
}

fn is_name_character(character: char) -> bool {
    character.is_ascii_alphanumeric() || matches!(character, '-' | '_')
}

impl AsRef<str> for ClaudeAccountName {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for ClaudeAccountName {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

#[derive(Clone, Copy, Debug, Error, Eq, PartialEq)]
#[error("account names are up to 12 letters, digits, '-' and '_', starting with a letter or digit")]
pub struct ClaudeAccountNameError;

/// A Claude or Codex login, as the home that stores it: a Claude home, or a Codex account's
/// `CODEX_HOME`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ClaudeAccount {
    pub name: ClaudeAccountName,
    pub home: ClaudeHome,
    pub harness: AgentHarness,
}

/// The share of a usage window used, in percent from 0 to 100.
#[derive(Clone, Copy, Debug, PartialEq, PartialOrd)]
pub struct UsagePercent(f32);

impl UsagePercent {
    /// A window used past its limit reads as full rather than failing both windows.
    pub fn try_new(percent: f32) -> Result<Self, UsagePercentError> {
        if percent.is_finite() && percent >= 0.0 {
            Ok(Self(percent.min(100.0)))
        } else {
            Err(UsagePercentError)
        }
    }

    #[must_use]
    pub const fn get(self) -> f32 {
        self.0
    }

    /// The share in whole percent, as meters and labels show it.
    #[must_use]
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "the share is within 0 to 100"
    )]
    pub fn whole(self) -> u8 {
        self.0.round() as u8
    }

    /// Whether the window is close to its limit, which clients draw as a warning.
    #[must_use]
    pub fn is_high(self) -> bool {
        self.0 >= USAGE_PERCENT_HIGH
    }
}

#[derive(Clone, Copy, Debug, Error, Eq, PartialEq)]
#[error("usage is a finite, non-negative percentage")]
pub struct UsagePercentError;

/// One limit window: how much of it is used and when it resets, each unknown when Claude leaves
/// it out.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct UsageWindow {
    pub used: Option<UsagePercent>,
    pub resets_at: Option<AgentTime>,
}

impl UsageWindow {
    /// A window past its reset has an unknown share rather than its former one.
    #[must_use]
    fn at(self, now: AgentTime) -> Self {
        let is_reset = self.resets_at.is_some_and(|resets_at| resets_at <= now);
        Self {
            used: self.used.filter(|_| !is_reset),
            ..self
        }
    }
}

/// One of an account's limit windows.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum UsageWindowKind {
    FiveHour,
    SevenDay,
}

/// An account's 5-hour and weekly windows, each absent when Claude did not report it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct UsageWindows {
    pub five_hour: Option<UsageWindow>,
    pub seven_day: Option<UsageWindow>,
}

impl UsageWindows {
    /// The window with the larger known share, the 5-hour one on a tie, for a one-figure summary.
    #[must_use]
    pub fn fuller(self) -> Option<(UsageWindowKind, UsageWindow)> {
        let known = |kind, window: Option<UsageWindow>| {
            window.and_then(|window| Some((kind, window, window.used?)))
        };
        match (
            known(UsageWindowKind::FiveHour, self.five_hour),
            known(UsageWindowKind::SevenDay, self.seven_day),
        ) {
            (Some(five_hour), Some(seven_day)) if seven_day.2 > five_hour.2 => {
                Some((seven_day.0, seven_day.1))
            }
            (Some((kind, window, _)), _) | (None, Some((kind, window, _))) => Some((kind, window)),
            (None, None) => None,
        }
    }

    #[must_use]
    fn at(self, now: AgentTime) -> Self {
        Self {
            five_hour: self.five_hour.map(|window| window.at(now)),
            seven_day: self.seven_day.map(|window| window.at(now)),
        }
    }

    fn resets(self) -> impl Iterator<Item = AgentTime> {
        [self.five_hour, self.seven_day]
            .into_iter()
            .flatten()
            .filter_map(|window| window.resets_at)
    }
}

/// Why an account has no usage to show.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum UsageUnavailableReason {
    /// The account has no login, or its login has no plan usage.
    SignIn,
    /// The stored login expired, and Claude Code could not renew it.
    LoginExpired,
    /// The stored login could not be read.
    Credentials,
    RateLimited,
    Offline,
    Failed,
    /// Its latest sample or failure is too old, or dated too far ahead, to stand for now.
    OutOfDate,
}

/// What an account's usage reads now.
#[derive(Clone, Debug, PartialEq)]
pub enum ClaudeUsage {
    /// Before the account's first sample or failure.
    Pending,
    Sampled {
        windows: UsageWindows,
        sampled_at: AgentTime,
    },
    Unavailable(UsageUnavailableReason),
}

#[derive(Clone, Debug, PartialEq)]
pub struct ClaudeAccountUsage {
    pub account: ClaudeAccount,
    pub usage: ClaudeUsage,
}

/// Every account's usage, the listed accounts first in their order.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ClaudeUsageSnapshot {
    pub accounts: Vec<ClaudeAccountUsage>,
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "test setup and assertions")]
mod tests {
    use super::*;

    fn home(path: &str) -> ClaudeHome {
        ClaudeHome::try_new(path.to_owned()).unwrap()
    }

    #[test]
    fn names_are_short_and_start_with_a_letter_or_digit() {
        for name in ["main", "alt_2", "work-account"] {
            assert!(
                ClaudeAccountName::try_new(name.to_owned()).is_ok(),
                "{name}"
            );
        }
        for name in ["", "-alt", "thirteen-char", "a b", "ált"] {
            assert!(
                ClaudeAccountName::try_new(name.to_owned()).is_err(),
                "{name}"
            );
        }
    }

    #[test]
    fn an_unlisted_home_is_named_after_its_directory() {
        let name =
            |path, is_default| ClaudeAccountName::from_home(&home(path), is_default).to_string();
        assert_eq!(name("/home/ana/.claude", true), "main");
        assert_eq!(name("/home/ana/.claude-alt", false), "claude-alt");
        assert_eq!(name("/srv/claude homes/.work.2", false), "work2");
        assert_eq!(
            name("/home/ana/.claude-for-a-long-time", false),
            "claude-for-a"
        );
        assert_eq!(name("/home/ana/...", false), "account");
    }

    #[test]
    fn the_fuller_window_sums_an_account_up() {
        let window = |percent| UsageWindow {
            used: UsagePercent::try_new(percent).ok(),
            resets_at: None,
        };
        let windows = |five_hour, seven_day| UsageWindows {
            five_hour,
            seven_day,
        };
        let fuller = |windows: UsageWindows| windows.fuller().map(|(kind, _)| kind);
        assert_eq!(
            fuller(windows(Some(window(64.0)), Some(window(38.0)))),
            Some(UsageWindowKind::FiveHour)
        );
        assert_eq!(
            fuller(windows(Some(window(40.0)), Some(window(72.0)))),
            Some(UsageWindowKind::SevenDay)
        );
        assert_eq!(
            fuller(windows(Some(window(50.0)), Some(window(50.0)))),
            Some(UsageWindowKind::FiveHour)
        );
        let unknown = UsageWindow {
            used: None,
            resets_at: None,
        };
        assert_eq!(
            fuller(windows(Some(unknown), Some(window(10.0)))),
            Some(UsageWindowKind::SevenDay)
        );
        assert_eq!(fuller(windows(Some(unknown), None)), None);
        assert_eq!(UsagePercent::try_new(63.5).unwrap().whole(), 64);
        assert!(UsagePercent::try_new(80.0).unwrap().is_high());
        assert!(!UsagePercent::try_new(79.9).unwrap().is_high());
    }

    #[test]
    fn usage_is_a_finite_percentage_and_full_past_the_limit() {
        assert_eq!(UsagePercent::try_new(101.5).unwrap().get(), 100.0);
        assert_eq!(UsagePercent::try_new(0.0).unwrap().get(), 0.0);
        for percent in [-1.0, f32::NAN, f32::INFINITY] {
            assert!(UsagePercent::try_new(percent).is_err(), "{percent}");
        }
    }
}
