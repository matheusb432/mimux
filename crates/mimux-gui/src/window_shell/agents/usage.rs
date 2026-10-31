//! Claude and Codex usage as the Agents sidebar shows it, after the MUX-0325 and MUX-0330 picks:
//! one line at its foot with each account's fuller window, and both windows with their resets in
//! a popover.

use mimux_models::{
    agents::{AgentElapsed, AgentHarness, AgentTime},
    claude_usage::{
        ClaudeUsage, ClaudeUsageSnapshot, UsageUnavailableReason, UsageWindow, UsageWindowKind,
    },
};

use super::elapsed_label;

/// What the sidebar's usage line draws; nothing while no account reports usage.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct UsageView {
    pub accounts: Vec<UsageAccountView>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct UsageAccountView {
    /// Absent while only one account reports usage.
    pub name: Option<String>,
    /// Which maker's icon marks the account.
    pub harness: AgentHarness,
    pub usage: UsageAccountState,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum UsageAccountState {
    /// Its first sample has not arrived.
    Pending,
    /// Why it has no usage to show.
    Unavailable(&'static str),
    Sampled {
        /// The window with the larger share, which the usage line shows.
        fuller: Option<UsageWindowView>,
        five_hour: Option<UsageWindowView>,
        seven_day: Option<UsageWindowView>,
    },
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct UsageWindowView {
    /// Such as `5h` or `week`, for an account without a name.
    pub kind: &'static str,
    pub percent: u8,
    /// Close to its limit, so it draws as a warning.
    pub high: bool,
    /// Such as `1h 52m`.
    pub resets_in: Option<String>,
}

impl UsageView {
    #[must_use]
    pub fn new(
        snapshot: &ClaudeUsageSnapshot,
        now: AgentTime,
        shown: &mimux_wire::usage_display::AccountsShown,
    ) -> Self {
        let visible = |account: &&mimux_models::claude_usage::ClaudeAccountUsage| {
            shown
                .visibility(&account.account.name)
                .allows(matches!(account.usage, ClaudeUsage::Sampled { .. }))
        };
        let named = snapshot.accounts.len() > 1;
        let accounts = snapshot
            .accounts
            .iter()
            .filter(visible)
            .map(|account| UsageAccountView {
                name: named.then(|| account.account.name.to_string()),
                harness: account.account.harness,
                usage: match &account.usage {
                    ClaudeUsage::Pending => UsageAccountState::Pending,
                    ClaudeUsage::Unavailable(reason) => {
                        UsageAccountState::Unavailable(reason_label(*reason))
                    }
                    ClaudeUsage::Sampled { windows, .. } => {
                        let window = |kind, window: Option<UsageWindow>| {
                            window.and_then(|window| window_view(kind, window, now))
                        };
                        UsageAccountState::Sampled {
                            fuller: windows
                                .fuller()
                                .and_then(|(kind, fuller)| window_view(kind, fuller, now)),
                            five_hour: window(UsageWindowKind::FiveHour, windows.five_hour),
                            seven_day: window(UsageWindowKind::SevenDay, windows.seven_day),
                        }
                    }
                },
            })
            .collect();
        Self { accounts }
    }
}

fn window_view(
    kind: UsageWindowKind,
    window: UsageWindow,
    now: AgentTime,
) -> Option<UsageWindowView> {
    let used = window.used?;
    Some(UsageWindowView {
        kind: match kind {
            UsageWindowKind::FiveHour => "5h",
            UsageWindowKind::SevenDay => "week",
        },
        percent: used.whole(),
        high: used.is_high(),
        resets_in: window
            .resets_at
            .map(|resets_at| elapsed_label(AgentElapsed::between(now, resets_at))),
    })
}

const fn reason_label(reason: UsageUnavailableReason) -> &'static str {
    match reason {
        UsageUnavailableReason::SignIn => "Open Claude Code to sign in",
        UsageUnavailableReason::LoginExpired => "Open Claude Code to renew the login",
        UsageUnavailableReason::Credentials => "Check the Claude Code sign-in",
        UsageUnavailableReason::RateLimited => "Rate limited, retrying",
        UsageUnavailableReason::Offline => "Offline, retrying",
        UsageUnavailableReason::Failed => "Usage unavailable",
        UsageUnavailableReason::OutOfDate => "Usage out of date",
    }
}

#[cfg(test)]
mod tests {
    use mimux_models::{
        agents::ClaudeHome,
        claude_usage::{
            ClaudeAccount, ClaudeAccountName, ClaudeAccountUsage, UsagePercent, UsageWindows,
        },
    };
    use mimux_wire::usage_display::{AccountVisibility, AccountsShown};

    use super::*;

    const HOUR: i64 = 3_600 * 1_000_000;

    fn name(text: &str) -> ClaudeAccountName {
        ClaudeAccountName::try_new(text.to_owned()).unwrap()
    }

    fn account(name: &str, usage: ClaudeUsage) -> ClaudeAccountUsage {
        ClaudeAccountUsage {
            account: ClaudeAccount {
                name: ClaudeAccountName::try_new(name.to_owned()).unwrap(),
                home: ClaudeHome::try_new(format!("/home/ana/.{name}")).unwrap(),
                harness: mimux_models::agents::AgentHarness::ClaudeCode,
            },
            usage,
        }
    }

    fn window(percent: f32, resets_in_hours: i64) -> UsageWindow {
        UsageWindow {
            used: UsagePercent::try_new(percent).ok(),
            resets_at: Some(AgentTime::from_unix_micros(resets_in_hours * HOUR)),
        }
    }

    fn sampled(five_hour: f32, seven_day: f32) -> ClaudeUsage {
        ClaudeUsage::Sampled {
            windows: UsageWindows {
                five_hour: Some(window(five_hour, 2)),
                seven_day: Some(window(seven_day, 50)),
            },
            sampled_at: AgentTime::from_unix_micros(0),
        }
    }

    #[test]
    fn each_account_shows_its_fuller_window_and_why_it_has_none() {
        let snapshot = ClaudeUsageSnapshot {
            accounts: vec![
                account("main", sampled(64.0, 38.0)),
                account("studio", sampled(41.0, 91.0)),
                account(
                    "lab",
                    ClaudeUsage::Unavailable(UsageUnavailableReason::LoginExpired),
                ),
            ],
        };
        let view = UsageView::new(
            &snapshot,
            AgentTime::from_unix_micros(0),
            &AccountsShown::default(),
        );
        let fuller = |index: usize| {
            match &view.accounts[index].usage {
                UsageAccountState::Sampled { fuller, .. } => fuller.clone(),
                UsageAccountState::Pending | UsageAccountState::Unavailable(_) => None,
            }
            .unwrap()
        };
        assert_eq!(view.accounts[0].name.as_deref(), Some("main"));
        assert_eq!(
            (fuller(0).kind, fuller(0).percent, fuller(0).high),
            ("5h", 64, false)
        );
        assert_eq!(fuller(0).resets_in.as_deref(), Some("2h 00m"));
        assert_eq!(
            (fuller(1).kind, fuller(1).percent, fuller(1).high),
            ("week", 91, true)
        );
        assert_eq!(fuller(1).resets_in.as_deref(), Some("2d 2h"));
        assert_eq!(
            view.accounts[2].usage,
            UsageAccountState::Unavailable("Open Claude Code to renew the login")
        );
    }

    #[test]
    fn a_lone_account_goes_unnamed() {
        let snapshot = ClaudeUsageSnapshot {
            accounts: vec![account("main", ClaudeUsage::Pending)],
        };
        let view = UsageView::new(
            &snapshot,
            AgentTime::from_unix_micros(0),
            &AccountsShown::default(),
        );
        assert_eq!(view.accounts[0].name, None);
        assert_eq!(view.accounts[0].usage, UsageAccountState::Pending);
    }
    #[test]
    fn shared_choices_filter_accounts_and_keep_names_from_the_tracked_snapshot() {
        let snapshot = ClaudeUsageSnapshot {
            accounts: vec![
                account("main", sampled(40.0, 20.0)),
                account("work", ClaudeUsage::Pending),
                account(
                    "lab",
                    ClaudeUsage::Unavailable(UsageUnavailableReason::OutOfDate),
                ),
            ],
        };
        let shown = AccountsShown::default()
            .with_visibility(name("main"), AccountVisibility::Hide)
            .with_visibility(name("lab"), AccountVisibility::OnlyWhenCurrent);
        let now = AgentTime::from_unix_micros(0);
        let view = UsageView::new(&snapshot, now, &shown);
        assert_eq!(view.accounts.len(), 1);
        assert_eq!(view.accounts[0].name.as_deref(), Some("work"));
        assert_eq!(view.accounts[0].usage, UsageAccountState::Pending);
        let shown = shown.with_visibility(name("work"), AccountVisibility::OnlyWhenCurrent);
        assert_eq!(UsageView::new(&snapshot, now, &shown).accounts, []);
        let shown = shown.with_visibility(name("main"), AccountVisibility::OnlyWhenCurrent);
        assert_eq!(UsageView::new(&snapshot, now, &shown).accounts.len(), 1);
    }
}
