//! Claude and Codex usage as the Agents sidebar shows it, after the MUX-0325 and MUX-0330 picks:
//! one line at its foot with each account's fuller window, or its week with the 5-hour share faint
//! beside it as [`SidebarUsageWindows`] chooses, and both windows with their resets in a popover.

use mimux_models::{
    agents::{AgentElapsed, AgentHarness, AgentTime},
    claude_usage::{
        ClaudeUsage, ClaudeUsageSnapshot, UsageUnavailableReason, UsageWindow, UsageWindowKind,
    },
};
use mimux_wire::usage_display::{SidebarUsageWindows, UsageDisplayChoices};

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
        /// The window the usage line shows with its meter.
        lead: Option<UsageWindowView>,
        /// The 5-hour window, drawn faint before the lead's share when the line shows the week
        /// with it.
        beside: Option<UsageWindowView>,
        five_hour: Option<UsageWindowView>,
        seven_day: Option<UsageWindowView>,
    },
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct UsageWindowView {
    /// `5h` or `wk`, which tags its share.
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
        choices: &UsageDisplayChoices,
    ) -> Self {
        let visible = |account: &&mimux_models::claude_usage::ClaudeAccountUsage| {
            choices
                .accounts_shown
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
                        let five_hour = window(UsageWindowKind::FiveHour, windows.five_hour);
                        let seven_day = window(UsageWindowKind::SevenDay, windows.seven_day);
                        let (lead, beside) = match (choices.sidebar_windows, &seven_day) {
                            (SidebarUsageWindows::Fuller, _) => (
                                windows
                                    .fuller()
                                    .and_then(|(kind, fuller)| window_view(kind, fuller, now)),
                                None,
                            ),
                            (SidebarUsageWindows::WeekWithFiveHour, Some(week)) => {
                                (Some(week.clone()), five_hour.clone())
                            }
                            (SidebarUsageWindows::WeekWithFiveHour, None) => {
                                (five_hour.clone(), None)
                            }
                        };
                        UsageAccountState::Sampled {
                            lead,
                            beside,
                            five_hour,
                            seven_day,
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
            UsageWindowKind::SevenDay => "wk",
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
        sampled_windows(Some(window(five_hour, 2)), Some(window(seven_day, 50)))
    }

    fn sampled_windows(
        five_hour: Option<UsageWindow>,
        seven_day: Option<UsageWindow>,
    ) -> ClaudeUsage {
        ClaudeUsage::Sampled {
            windows: UsageWindows {
                five_hour,
                seven_day,
            },
            sampled_at: AgentTime::from_unix_micros(0),
        }
    }

    /// A usage line figure's kind and share.
    type Figure = Option<(&'static str, u8)>;

    /// Each account's lead and beside figures.
    fn lines(view: &UsageView) -> Vec<(Figure, Figure)> {
        let figure = |window: &Option<UsageWindowView>| {
            window.as_ref().map(|window| (window.kind, window.percent))
        };
        view.accounts
            .iter()
            .map(|account| match &account.usage {
                UsageAccountState::Sampled { lead, beside, .. } => (figure(lead), figure(beside)),
                UsageAccountState::Pending | UsageAccountState::Unavailable(_) => (None, None),
            })
            .collect()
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
            &UsageDisplayChoices::default(),
        );
        let fuller = |index: usize| {
            match &view.accounts[index].usage {
                UsageAccountState::Sampled { lead, .. } => lead.clone(),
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
            ("wk", 91, true)
        );
        assert_eq!(fuller(1).resets_in.as_deref(), Some("2d 2h"));
        assert_eq!(
            lines(&view)[..2],
            [(Some(("5h", 64)), None), (Some(("wk", 91)), None)]
        );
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
            &UsageDisplayChoices::default(),
        );
        assert_eq!(view.accounts[0].name, None);
        assert_eq!(view.accounts[0].usage, UsageAccountState::Pending);
    }
    #[test]
    fn the_week_choice_leads_with_the_week_and_puts_the_five_hour_share_beside_it() {
        let snapshot = ClaudeUsageSnapshot {
            accounts: vec![
                account("main", sampled(15.0, 3.0)),
                account("weekly", sampled_windows(None, Some(window(40.0, 50)))),
                account("hourly", sampled_windows(Some(window(70.0, 2)), None)),
            ],
        };
        let choices = UsageDisplayChoices {
            sidebar_windows: SidebarUsageWindows::WeekWithFiveHour,
            ..UsageDisplayChoices::default()
        };

        let view = UsageView::new(&snapshot, AgentTime::from_unix_micros(0), &choices);

        assert_eq!(
            lines(&view),
            [
                (Some(("wk", 3)), Some(("5h", 15))),
                (Some(("wk", 40)), None),
                (Some(("5h", 70)), None),
            ]
        );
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
        let view_with = |accounts_shown: &AccountsShown| {
            let choices = UsageDisplayChoices {
                accounts_shown: accounts_shown.clone(),
                ..UsageDisplayChoices::default()
            };
            UsageView::new(&snapshot, now, &choices)
        };
        let view = view_with(&shown);
        assert_eq!(view.accounts.len(), 1);
        assert_eq!(view.accounts[0].name.as_deref(), Some("work"));
        assert_eq!(view.accounts[0].usage, UsageAccountState::Pending);
        let shown = shown.with_visibility(name("work"), AccountVisibility::OnlyWhenCurrent);
        assert_eq!(view_with(&shown).accounts, []);
        let shown = shown.with_visibility(name("main"), AccountVisibility::OnlyWhenCurrent);
        assert_eq!(view_with(&shown).accounts.len(), 1);
    }
}
