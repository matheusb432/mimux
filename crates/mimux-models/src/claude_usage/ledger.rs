//! Each account's latest sample and failure, from the status lines of its sessions and from the
//! fetcher, and what they read at a given moment.

use super::{
    ClaudeAccount, ClaudeAccountName, ClaudeAccountUsage, ClaudeUsage, ClaudeUsageSnapshot,
    UsageUnavailableReason, UsageWindows,
};
use crate::agents::{AgentHarness, AgentTime, ClaudeHome};

/// Bounds the homes seen only through status lines.
pub const CLAUDE_ACCOUNTS_REPORTED_MAX: usize = 4;
const MICROS_PER_MINUTE: i64 = 60 * 1_000_000;
/// How long a sample stands for now, and how far ahead of the clock one may be dated.
const SAMPLE_AGE_MAX_MICROS: i64 = 10 * MICROS_PER_MINUTE;
/// How late a promised retry may come, its request's timeout included, before the failure it
/// follows is out of date.
const RETRY_LATENESS_MAX_MICROS: i64 = 2 * MICROS_PER_MINUTE;

/// A refresh that read no usage, and when the fetcher means to try again.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct UsageFailure {
    pub reason: UsageUnavailableReason,
    pub failed_at: AgentTime,
    pub retry_at: AgentTime,
}

#[derive(Clone, Debug)]
struct LedgerEntry {
    account: ClaudeAccount,
    sample: Option<(UsageWindows, AgentTime)>,
    failure: Option<UsageFailure>,
}

impl LedgerEntry {
    fn new(account: ClaudeAccount) -> Self {
        Self {
            account,
            sample: None,
            failure: None,
        }
    }

    /// Keeps the newer of the held sample and this one.
    fn record_sample(&mut self, windows: UsageWindows, sampled_at: AgentTime) -> bool {
        if self.sample.is_some_and(|(_, held_at)| held_at > sampled_at) {
            return false;
        }
        let sample = Some((windows, sampled_at));
        let is_changed = self.sample != sample;
        self.sample = sample;
        is_changed
    }

    /// A current sample stands, whichever source took it; without one, a current failure says why
    /// there is none.
    fn usage_at(&self, now: AgentTime) -> ClaudeUsage {
        if let Some((windows, sampled_at)) = self.sample.filter(|(_, at)| is_current(*at, now)) {
            return ClaudeUsage::Sampled {
                windows: windows.at(now),
                sampled_at,
            };
        }
        if let Some(failure) = self.failure.filter(|failure| failure.is_current(now)) {
            return ClaudeUsage::Unavailable(failure.reason);
        }
        if self.sample.is_some() || self.failure.is_some() {
            ClaudeUsage::Unavailable(UsageUnavailableReason::OutOfDate)
        } else {
            ClaudeUsage::Pending
        }
    }

    /// The moments after `now` at which this entry may read differently.
    fn changes_after(&self, now: AgentTime) -> impl Iterator<Item = AgentTime> {
        let sample = self.sample.into_iter().flat_map(|(windows, sampled_at)| {
            [
                shifted(sampled_at, -SAMPLE_AGE_MAX_MICROS),
                shifted(sampled_at, SAMPLE_AGE_MAX_MICROS + 1),
            ]
            .into_iter()
            .chain(windows.resets())
        });
        let failure = self.failure.into_iter().flat_map(|failure| {
            [
                shifted(failure.failed_at, -SAMPLE_AGE_MAX_MICROS),
                shifted(failure.retry_at, RETRY_LATENESS_MAX_MICROS + 1),
            ]
        });
        sample.chain(failure).filter(move |moment| *moment > now)
    }
}

impl UsageFailure {
    fn is_current(self, now: AgentTime) -> bool {
        now <= shifted(self.retry_at, RETRY_LATENESS_MAX_MICROS)
            && self.failed_at <= shifted(now, SAMPLE_AGE_MAX_MICROS)
    }
}

/// Taken no more than ten minutes before or after `now`.
fn is_current(at: AgentTime, now: AgentTime) -> bool {
    now <= shifted(at, SAMPLE_AGE_MAX_MICROS) && at <= shifted(now, SAMPLE_AGE_MAX_MICROS)
}

fn shifted(time: AgentTime, micros: i64) -> AgentTime {
    AgentTime::from_unix_micros(time.unix_micros().saturating_add(micros))
}

/// The usage of the listed accounts and of the homes status lines report.
#[derive(Clone, Debug)]
pub struct ClaudeUsageLedger {
    entries: Vec<LedgerEntry>,
    listed_count: usize,
    /// The home of a session that names none, which runs without `CLAUDE_CONFIG_DIR`.
    default_home: Option<ClaudeHome>,
}

impl ClaudeUsageLedger {
    #[must_use]
    pub fn new(listed: Vec<ClaudeAccount>, default_home: Option<ClaudeHome>) -> Self {
        Self {
            listed_count: listed.len(),
            entries: listed.into_iter().map(LedgerEntry::new).collect(),
            default_home,
        }
    }

    /// Records usage a status line read for the account under `home`, or under the default home
    /// when `None`. A home no list names joins after the listed accounts, up to
    /// [`CLAUDE_ACCOUNTS_REPORTED_MAX`] of them. Returns whether the ledger changed.
    pub fn record_sample(
        &mut self,
        home: Option<&ClaudeHome>,
        windows: UsageWindows,
        sampled_at: AgentTime,
    ) -> bool {
        let Some(home) = home.or(self.default_home.as_ref()).cloned() else {
            return false;
        };
        if let Some(entry) = self.entry_mut(&home) {
            return entry.record_sample(windows, sampled_at);
        }
        if self.entries.len() - self.listed_count >= CLAUDE_ACCOUNTS_REPORTED_MAX {
            return false;
        }
        let is_default = self.default_home.as_ref() == Some(&home);
        let mut entry = LedgerEntry::new(ClaudeAccount {
            name: ClaudeAccountName::from_home(&home, is_default),
            home,
            harness: AgentHarness::ClaudeCode,
        });
        entry.record_sample(windows, sampled_at);
        self.entries.push(entry);
        true
    }

    /// Records a refresh of the account under `home`: its usage, which settles its failure, or why
    /// it read none. Returns whether the ledger changed.
    pub fn record_refresh(
        &mut self,
        home: &ClaudeHome,
        refreshed: Result<(UsageWindows, AgentTime), UsageFailure>,
    ) -> bool {
        let Some(entry) = self.entry_mut(home) else {
            return false;
        };
        match refreshed {
            Ok((windows, sampled_at)) => {
                let is_settled = entry.failure.take().is_some();
                entry.record_sample(windows, sampled_at) || is_settled
            }
            Err(failure) => {
                let is_changed = entry.failure != Some(failure);
                entry.failure = Some(failure);
                is_changed
            }
        }
    }

    fn entry_mut(&mut self, home: &ClaudeHome) -> Option<&mut LedgerEntry> {
        self.entries
            .iter_mut()
            .find(|entry| &entry.account.home == home)
    }

    #[must_use]
    pub fn snapshot_at(&self, now: AgentTime) -> ClaudeUsageSnapshot {
        ClaudeUsageSnapshot {
            accounts: self
                .entries
                .iter()
                .map(|entry| ClaudeAccountUsage {
                    account: entry.account.clone(),
                    usage: entry.usage_at(now),
                })
                .collect(),
        }
    }

    /// The first moment after `now` at which the snapshot may read differently without a new
    /// record: a sample or failure turning out of date or current, or a window resetting.
    #[must_use]
    pub fn next_change_after(&self, now: AgentTime) -> Option<AgentTime> {
        self.entries
            .iter()
            .flat_map(|entry| entry.changes_after(now))
            .min()
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "test setup and assertions")]
mod tests {
    use super::*;
    use crate::claude_usage::{UsagePercent, UsageWindow};

    const MINUTE: i64 = MICROS_PER_MINUTE;
    const NOW: i64 = 1_791_000_000_000_000;

    fn at(minutes: i64) -> AgentTime {
        AgentTime::from_unix_micros(NOW + minutes * MINUTE)
    }

    fn home(path: &str) -> ClaudeHome {
        ClaudeHome::try_new(path.to_owned()).unwrap()
    }

    fn account(name: &str, path: &str) -> ClaudeAccount {
        ClaudeAccount {
            name: ClaudeAccountName::try_new(name.to_owned()).unwrap(),
            home: home(path),
            harness: AgentHarness::ClaudeCode,
        }
    }

    fn windows(five_hour: f32, resets_at: Option<AgentTime>) -> UsageWindows {
        UsageWindows {
            five_hour: Some(UsageWindow {
                used: Some(UsagePercent::try_new(five_hour).unwrap()),
                resets_at,
            }),
            seven_day: None,
        }
    }

    fn failure(reason: UsageUnavailableReason, failed_at: i64, retry_at: i64) -> UsageFailure {
        UsageFailure {
            reason,
            failed_at: at(failed_at),
            retry_at: at(retry_at),
        }
    }

    fn usage(ledger: &ClaudeUsageLedger, minutes: i64) -> Vec<ClaudeUsage> {
        ledger
            .snapshot_at(at(minutes))
            .accounts
            .into_iter()
            .map(|account| account.usage)
            .collect()
    }

    fn names(ledger: &ClaudeUsageLedger) -> Vec<String> {
        ledger
            .snapshot_at(at(0))
            .accounts
            .iter()
            .map(|account| account.account.name.to_string())
            .collect()
    }

    fn listed_main() -> ClaudeUsageLedger {
        ClaudeUsageLedger::new(
            vec![account("main", "/home/ana/.claude")],
            Some(home("/home/ana/.claude")),
        )
    }

    #[test]
    fn a_sample_stands_for_ten_minutes_either_side_of_its_time() {
        let mut ledger = listed_main();
        assert_eq!(usage(&ledger, 0), [ClaudeUsage::Pending]);

        assert!(ledger.record_sample(None, windows(25.0, None), at(0)));
        let sampled = ClaudeUsage::Sampled {
            windows: windows(25.0, None),
            sampled_at: at(0),
        };
        for minutes in [-10, 0, 10] {
            assert_eq!(
                usage(&ledger, minutes),
                std::slice::from_ref(&sampled),
                "{minutes}"
            );
        }
        for minutes in [-11, 11] {
            assert_eq!(
                usage(&ledger, minutes),
                [ClaudeUsage::Unavailable(UsageUnavailableReason::OutOfDate)],
                "{minutes}"
            );
        }
    }

    #[test]
    fn the_newest_sample_wins_whichever_source_took_it() {
        let main = home("/home/ana/.claude");
        let mut ledger = listed_main();

        ledger.record_refresh(&main, Ok((windows(30.0, None), at(2))));
        assert!(!ledger.record_sample(None, windows(20.0, None), at(1)));
        assert!(ledger.record_sample(None, windows(40.0, None), at(3)));
        assert_eq!(
            usage(&ledger, 3),
            [ClaudeUsage::Sampled {
                windows: windows(40.0, None),
                sampled_at: at(3),
            }]
        );
    }

    #[test]
    fn a_failure_shows_once_no_current_sample_stands_until_its_retry_is_late() {
        let main = home("/home/ana/.claude");
        let mut ledger = listed_main();
        ledger.record_sample(None, windows(25.0, None), at(0));

        let limited = failure(UsageUnavailableReason::RateLimited, 5, 35);
        assert!(ledger.record_refresh(&main, Err(limited)));
        assert!(matches!(usage(&ledger, 5)[0], ClaudeUsage::Sampled { .. }));
        let rate_limited = ClaudeUsage::Unavailable(UsageUnavailableReason::RateLimited);
        assert_eq!(usage(&ledger, 11), std::slice::from_ref(&rate_limited));
        assert_eq!(usage(&ledger, 37), [rate_limited]);
        assert_eq!(
            usage(&ledger, 38),
            [ClaudeUsage::Unavailable(UsageUnavailableReason::OutOfDate)],
            "a fetcher that stopped leaves its failure out of date"
        );
    }

    #[test]
    fn a_successful_refresh_settles_the_failure() {
        let main = home("/home/ana/.claude");
        let mut ledger = listed_main();
        ledger.record_refresh(
            &main,
            Err(failure(UsageUnavailableReason::RateLimited, 0, 30)),
        );

        assert!(ledger.record_refresh(&main, Ok((windows(26.0, None), at(1)))));
        assert_eq!(
            usage(&ledger, 12),
            [ClaudeUsage::Unavailable(UsageUnavailableReason::OutOfDate)]
        );
    }

    #[test]
    fn a_window_past_its_reset_reads_unknown() {
        let mut ledger = listed_main();
        ledger.record_sample(None, windows(90.0, Some(at(5))), at(0));

        let five_hour = match &usage(&ledger, 5)[0] {
            ClaudeUsage::Sampled { windows, .. } => windows.five_hour,
            ClaudeUsage::Pending | ClaudeUsage::Unavailable(_) => None,
        };
        assert_eq!(
            five_hour,
            Some(UsageWindow {
                used: None,
                resets_at: Some(at(5)),
            })
        );
        assert_eq!(ledger.next_change_after(at(0)), Some(at(5)));
    }

    #[test]
    fn homes_only_status_lines_report_follow_the_listed_accounts_up_to_a_bound() {
        let mut ledger = ClaudeUsageLedger::new(
            vec![account("alt", "/home/ana/.claude-alt")],
            Some(home("/home/ana/.claude")),
        );

        ledger.record_sample(None, windows(1.0, None), at(0));
        ledger.record_sample(
            Some(&home("/home/ana/.claude-alt")),
            windows(2.0, None),
            at(0),
        );
        for index in 0..CLAUDE_ACCOUNTS_REPORTED_MAX {
            let path = format!("/home/ana/.claude-{index}");
            ledger.record_sample(Some(&home(&path)), windows(3.0, None), at(0));
        }

        assert_eq!(
            names(&ledger),
            ["alt", "main", "claude-0", "claude-1", "claude-2"]
        );
        assert!(!ledger.record_refresh(
            &home("/home/ana/.claude-other"),
            Err(failure(UsageUnavailableReason::Failed, 0, 5)),
        ));
    }

    #[test]
    fn without_a_default_home_an_unnamed_report_is_dropped() {
        let mut ledger = ClaudeUsageLedger::new(Vec::new(), None);

        assert!(!ledger.record_sample(None, windows(1.0, None), at(0)));
        assert_eq!(ledger.snapshot_at(at(0)), ClaudeUsageSnapshot::default());
    }

    #[test]
    fn the_next_change_is_the_earliest_turn_out_of_date() {
        let main = home("/home/ana/.claude");
        let mut ledger = listed_main();
        assert_eq!(ledger.next_change_after(at(0)), None);

        ledger.record_sample(None, windows(1.0, None), at(0));
        assert_eq!(
            ledger.next_change_after(at(0)),
            Some(AgentTime::from_unix_micros(NOW + 10 * MINUTE + 1))
        );
        ledger.record_refresh(&main, Err(failure(UsageUnavailableReason::Offline, 0, 1)));
        assert_eq!(
            ledger.next_change_after(at(0)),
            Some(AgentTime::from_unix_micros(NOW + 3 * MINUTE + 1))
        );
    }
}
