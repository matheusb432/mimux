//! Pet adapters for the shared account display preferences.

pub use mimux_wire::usage_display::AccountVisibility;
use serde::{Deserialize, Serialize};

use super::{TrackedUsage, UsageView};
use crate::accounts::AccountName;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct AccountsShown(mimux_wire::usage_display::AccountsShown);

impl From<mimux_wire::usage_display::AccountsShown> for AccountsShown {
    fn from(shown: mimux_wire::usage_display::AccountsShown) -> Self {
        Self(shown)
    }
}

impl AccountsShown {
    pub fn visibility(&self, name: &AccountName) -> AccountVisibility {
        self.0.visibility(name.as_ref())
    }

    #[cfg(test)]
    #[must_use]
    pub fn with_visibility(&self, name: AccountName, visibility: AccountVisibility) -> Self {
        Self(self.0.with_visibility(name.into(), visibility))
    }

    pub fn drawn(&self, usage: &TrackedUsage) -> Vec<AccountName> {
        usage
            .accounts()
            .iter()
            .filter(|account| {
                self.visibility(&account.account.name)
                    .allows(matches!(account.view, UsageView::Windows { .. }))
            })
            .map(|account| account.account.name.clone())
            .collect()
    }

    pub(super) fn is_placeholder_shown(&self) -> bool {
        self.0.is_placeholder_shown()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        accounts::{Account, ClaudeHome},
        desk::usage::{AccountUsage, WindowView},
    };

    fn name(text: &str) -> AccountName {
        AccountName::parse(text).unwrap()
    }

    fn usage() -> TrackedUsage {
        TrackedUsage::Accounts(
            [
                (
                    "main",
                    UsageView::Windows {
                        five_hour: WindowView::Unknown,
                        seven_day: WindowView::Unknown,
                    },
                ),
                ("alt", UsageView::Unavailable("—")),
            ]
            .into_iter()
            .map(|(text, view)| AccountUsage {
                account: Account {
                    name: name(text),
                    home: ClaudeHome::try_new(format!("/test/{text}")).unwrap(),
                    harness: mimux_models::agents::AgentHarness::ClaudeCode,
                },
                view,
            })
            .collect(),
        )
    }

    #[test]
    fn each_account_can_be_shown_hidden_or_require_a_current_sample() {
        let usage = usage();
        let shown = AccountsShown::default();
        assert_eq!(shown.drawn(&usage), [name("main"), name("alt")]);
        let current = shown.with_visibility(name("alt"), AccountVisibility::OnlyWhenCurrent);
        assert_eq!(current.drawn(&usage), [name("main")]);
        let hidden = current.with_visibility(name("main"), AccountVisibility::Hide);
        assert_eq!(hidden.drawn(&usage), []);
        assert!(!hidden.is_placeholder_shown());
        assert_eq!(
            hidden
                .with_visibility(name("alt"), AccountVisibility::Show)
                .drawn(&usage),
            [name("alt")]
        );
    }

    #[test]
    fn saved_choices_preserve_hidden_accounts_and_legacy_preferences() {
        let all: AccountsShown = serde_json::from_str(r#"{"kind":"all"}"#).unwrap();
        assert_eq!(all, AccountsShown::default());
        let picked: AccountsShown =
            serde_json::from_str(r#"{"kind":"picked","accounts":["alt"]}"#).unwrap();
        assert_eq!(picked.drawn(&usage()), [name("alt")]);
        assert_eq!(picked.visibility(&name("new")), AccountVisibility::Hide);
        let current: AccountsShown = serde_json::from_str(r#"{"kind":"recently-used"}"#).unwrap();
        assert_eq!(current.drawn(&usage()), [name("main")]);
        assert!(!current.is_placeholder_shown());
        let hidden = AccountsShown::default()
            .with_visibility(name("main"), AccountVisibility::Hide)
            .with_visibility(name("alt"), AccountVisibility::Hide);
        let restored: AccountsShown =
            serde_json::from_slice(&serde_json::to_vec(&hidden).unwrap()).unwrap();
        assert_eq!(restored, hidden);
        assert_eq!(restored.drawn(&usage()), []);
    }
}
