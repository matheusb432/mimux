use mimux_models::HostSession;

use super::{
    scale::Scale,
    usage::{
        TrackedUsage, UsageView, Utilization, WindowView,
        accounts_shown::AccountVisibility,
        widget::{attachment::Attachment, scale::WidgetScale, tag::WidgetStyle},
    },
    waiting::WaitingRow,
};
use crate::accounts::AccountName;

const USAGE_UNAVAILABLE: &str = "Usage unavailable";

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum MenuAction {
    /// Shows the session in mimux-gui.
    OpenSession(HostSession),
    OpenSessions,
    OpenSettings,
    SetBothVisible(bool),
    SetPetVisible(bool),
    SetUsageVisible(bool),
    SetUsageStyle(WidgetStyle),
    SetUsageAttachment(Attachment),
    SetUsageFiveHourShown(bool),
    SetUsageScale(WidgetScale),
    SetUsageAccountVisibility(AccountName, AccountVisibility),
    ResetPetPosition,
    ResetUsagePosition,
    SetScale(Scale),
    FloorBottom,
    ChooseFloor,
    WalkDefaultWidth,
    WalkScreen,
    ChooseWalkRange,
    Quit,
}

/// What the right-click and tray menus show: the visibility switches, and the size their text
/// takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct MenuSettings {
    pub is_pet_visible: bool,
    pub is_usage_visible: bool,
    pub scale: Scale,
}

/// What the right-click menu shows beside its fixed rows: the sessions that wait on the user,
/// counted in its status strip and listed as its first rows, and each tracked account's week.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct MenuStatus {
    /// The sessions waiting on the user, as Clawd's card lists them.
    pub(super) waiting: Vec<WaitingRow>,
    /// Sessions Clawd counted done since the user last looked.
    pub(super) done_count: usize,
    /// One per tracked account, in the list's order; at least one.
    pub(super) readings: Vec<AccountReading>,
}

/// One account's usage in the status strip, named while Clawd tracks several.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct AccountReading {
    pub(super) name: Option<AccountName>,
    pub(super) reading: UsageReading,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum UsageReading {
    Used {
        weekly: Utilization,
        /// The 5-hour window's share used, unless the service has none to report.
        five_hour: Option<Utilization>,
    },
    /// Why the week has no percentage to show.
    Unavailable(&'static str),
}

impl MenuStatus {
    pub(super) fn new(waiting: Vec<WaitingRow>, done_count: usize, usage: &TrackedUsage) -> Self {
        let is_named = usage.is_named();
        let readings: Vec<AccountReading> = usage
            .accounts()
            .iter()
            .map(|account| AccountReading {
                name: is_named.then(|| account.account.name.clone()),
                reading: UsageReading::from_view(&account.view),
            })
            .collect();
        let readings = match usage {
            TrackedUsage::Unavailable(message) => vec![AccountReading::unnamed(message)],
            TrackedUsage::Accounts(_) if readings.is_empty() => {
                vec![AccountReading::unnamed(USAGE_UNAVAILABLE)]
            }
            TrackedUsage::Accounts(_) => readings,
        };
        Self {
            waiting,
            done_count,
            readings,
        }
    }
}

impl AccountReading {
    fn unnamed(message: &'static str) -> Self {
        Self {
            name: None,
            reading: UsageReading::Unavailable(message),
        }
    }
}

impl UsageReading {
    fn from_view(view: &UsageView) -> Self {
        match view {
            UsageView::Unavailable(message) => Self::Unavailable(message),
            UsageView::Windows {
                five_hour,
                seven_day,
            } => match seven_day {
                WindowView::Sampled { used, .. } => Self::Used {
                    weekly: *used,
                    five_hour: match five_hour {
                        WindowView::Sampled { used, .. } => Some(*used),
                        WindowView::Updating | WindowView::Unknown => None,
                    },
                },
                WindowView::Updating => Self::Unavailable("Weekly usage updating"),
                WindowView::Unknown => Self::Unavailable("Weekly usage unavailable"),
            },
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(super) enum MenuItem {
    /// A session waiting on the user, which the row opens in mimux-gui.
    Session(WaitingRow),
    Action {
        action: MenuAction,
        label: &'static str,
    },
    Switch {
        action: MenuAction,
        label: &'static str,
        is_on: bool,
    },
}

impl MenuSettings {
    /// The menu's groups: the sessions waiting on the user, the panels, the visibility switches,
    /// and quitting. Every other setting lives in the settings window.
    pub(super) fn groups(self, waiting: &[WaitingRow]) -> Vec<Vec<MenuItem>> {
        let sessions = waiting.iter().cloned().map(MenuItem::Session).collect();
        let is_any_visible = self.is_pet_visible || self.is_usage_visible;
        let views = vec![
            action(
                MenuAction::SetBothVisible(!is_any_visible),
                if is_any_visible {
                    "Hide both"
                } else {
                    "Show both"
                },
            ),
            MenuItem::Switch {
                action: MenuAction::SetPetVisible(!self.is_pet_visible),
                label: "Desktop pet",
                is_on: self.is_pet_visible,
            },
            MenuItem::Switch {
                action: MenuAction::SetUsageVisible(!self.is_usage_visible),
                label: "Usage widget",
                is_on: self.is_usage_visible,
            },
        ];
        [
            sessions,
            vec![
                action(MenuAction::OpenSessions, "Sessions"),
                action(MenuAction::OpenSettings, "Settings…"),
            ],
            views,
            vec![action(MenuAction::Quit, "Quit Clawd")],
        ]
        .into_iter()
        .filter(|group| !group.is_empty())
        .collect()
    }
}

fn action(action: MenuAction, label: &'static str) -> MenuItem {
    MenuItem::Action { action, label }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        accounts::{Account, ClaudeHome},
        desk::usage::AccountUsage,
    };

    fn waiting_row(name: &str) -> WaitingRow {
        WaitingRow {
            session: HostSession::local(
                mimux_models::SessionName::try_new(name.to_owned()).unwrap(),
            ),
            name: name.to_owned(),
            project: None,
            host: None,
        }
    }

    fn account(name: &str, view: UsageView) -> AccountUsage {
        AccountUsage {
            account: Account {
                name: AccountName::parse(name).unwrap(),
                home: ClaudeHome::try_new(String::from(&format!("/home/ana/.{name}"))).unwrap(),
                harness: mimux_models::agents::AgentHarness::ClaudeCode,
            },
            view,
        }
    }

    fn weekly(percent: f32) -> UsageView {
        UsageView::Windows {
            five_hour: WindowView::Unknown,
            seven_day: WindowView::Sampled {
                used: Utilization::try_from(percent).unwrap(),
                resets_in: None,
            },
        }
    }

    #[test]
    fn the_status_names_weeks_only_among_several_accounts() {
        let usage = TrackedUsage::Accounts(vec![
            account("main", weekly(93.0)),
            account("alt", UsageView::Unavailable("Offline, retrying")),
        ]);
        let status = MenuStatus::new(Vec::new(), 3, &usage);

        assert_eq!(status.done_count, 3);
        assert_eq!(
            status.readings,
            [
                AccountReading {
                    name: AccountName::parse("main"),
                    reading: UsageReading::Used {
                        weekly: Utilization::try_from(93.0).unwrap(),
                        five_hour: None,
                    },
                },
                AccountReading {
                    name: AccountName::parse("alt"),
                    reading: UsageReading::Unavailable("Offline, retrying"),
                },
            ]
        );

        let lone = TrackedUsage::Accounts(vec![account("main", weekly(40.0))]);
        assert_eq!(MenuStatus::new(Vec::new(), 0, &lone).readings[0].name, None);
    }

    #[test]
    fn without_usage_the_status_still_reads_one_week() {
        let status = MenuStatus::new(Vec::new(), 0, &TrackedUsage::Unavailable("Loading usage"));

        assert_eq!(status.readings, [AccountReading::unnamed("Loading usage")]);
        assert_eq!(
            MenuStatus::new(Vec::new(), 0, &TrackedUsage::Accounts(Vec::new())).readings,
            [AccountReading::unnamed(USAGE_UNAVAILABLE)]
        );
    }

    #[test]
    fn waiting_sessions_lead_the_menu_in_a_group_of_their_own() {
        let settings = MenuSettings {
            is_pet_visible: true,
            is_usage_visible: true,
            scale: Scale::One,
        };
        let waiting = [waiting_row("orchard"), waiting_row("shed")];

        let groups = settings.groups(&waiting);

        assert_eq!(
            groups[0],
            [
                MenuItem::Session(waiting_row("orchard")),
                MenuItem::Session(waiting_row("shed")),
            ]
        );
        assert_eq!(groups[1..], settings.groups(&[]));
        assert!(
            settings
                .groups(&[])
                .iter()
                .flatten()
                .all(|item| !matches!(item, MenuItem::Session(_))),
            "nothing waiting leaves no session rows"
        );
    }
}
