//! Shared native account display preferences, persisted in the pet’s widget state.

use std::collections::{BTreeMap, BTreeSet};

use mimux_models::claude_usage::{ClaudeAccountName, ClaudeAccountNameError};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum AccountVisibility {
    #[default]
    Show,
    Hide,
    OnlyWhenCurrent,
}

impl AccountVisibility {
    pub const ALL: [Self; 3] = [Self::Show, Self::Hide, Self::OnlyWhenCurrent];

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Show => "Show",
            Self::Hide => "Hide",
            Self::OnlyWhenCurrent => "Only when current",
        }
    }

    #[must_use]
    pub const fn allows(self, is_current: bool) -> bool {
        match self {
            Self::Show => true,
            Self::Hide => false,
            Self::OnlyWhenCurrent => is_current,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "SavedAccountsShown", into = "SavedAccountsShown")]
pub struct AccountsShown {
    mode_default: AccountVisibility,
    accounts: BTreeMap<ClaudeAccountName, AccountVisibility>,
}

impl AccountsShown {
    #[must_use]
    pub fn visibility(&self, name: &ClaudeAccountName) -> AccountVisibility {
        self.accounts
            .get(name)
            .copied()
            .unwrap_or(self.mode_default)
    }

    #[must_use]
    pub fn with_visibility(&self, name: ClaudeAccountName, visibility: AccountVisibility) -> Self {
        let mut shown = self.clone();
        shown.accounts.insert(name, visibility);
        shown
    }

    /// Before an account list arrives, a Show choice permits the loading or server message.
    #[must_use]
    pub fn is_placeholder_shown(&self) -> bool {
        if self.accounts.is_empty() {
            self.mode_default == AccountVisibility::Show
        } else {
            self.accounts
                .values()
                .any(|mode| *mode == AccountVisibility::Show)
        }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(untagged)]
enum SavedAccountsShown {
    Current {
        mode_default: AccountVisibility,
        accounts: BTreeMap<String, AccountVisibility>,
    },
    Legacy(LegacyAccountsShown),
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
enum LegacyAccountsShown {
    All,
    Picked { accounts: BTreeSet<String> },
    RecentlyUsed,
}

impl TryFrom<SavedAccountsShown> for AccountsShown {
    type Error = ClaudeAccountNameError;

    fn try_from(saved: SavedAccountsShown) -> Result<Self, Self::Error> {
        Ok(match saved {
            SavedAccountsShown::Current {
                mode_default,
                accounts,
            } => Self {
                mode_default,
                accounts: accounts
                    .into_iter()
                    .map(|(name, visibility)| Ok((ClaudeAccountName::try_new(name)?, visibility)))
                    .collect::<Result<_, Self::Error>>()?,
            },
            SavedAccountsShown::Legacy(LegacyAccountsShown::All) => Self::default(),
            SavedAccountsShown::Legacy(LegacyAccountsShown::Picked { accounts }) => Self {
                mode_default: AccountVisibility::Hide,
                accounts: accounts
                    .into_iter()
                    .map(|name| Ok((ClaudeAccountName::try_new(name)?, AccountVisibility::Show)))
                    .collect::<Result<_, Self::Error>>()?,
            },
            SavedAccountsShown::Legacy(LegacyAccountsShown::RecentlyUsed) => Self {
                mode_default: AccountVisibility::OnlyWhenCurrent,
                accounts: BTreeMap::new(),
            },
        })
    }
}

impl From<AccountsShown> for SavedAccountsShown {
    fn from(shown: AccountsShown) -> Self {
        Self::Current {
            mode_default: shown.mode_default,
            accounts: shown
                .accounts
                .into_iter()
                .map(|(name, visibility)| (name.to_string(), visibility))
                .collect(),
        }
    }
}

/// Reads the account choices from the pet's saved widget placement, including older files.
pub fn decode_pet_accounts_shown(text: &str) -> Result<AccountsShown, serde_json::Error> {
    #[derive(Deserialize)]
    struct Placement {
        #[serde(default)]
        accounts_shown: AccountsShown,
    }
    serde_json::from_str::<Placement>(text).map(|placement| placement.accounts_shown)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_account_keys_use_the_account_name_invariant_in_current_and_legacy_choices() {
        for name in ["", "-work", "work account", "account_name_too_long"] {
            for value in [
                serde_json::json!({"mode_default":"show", "accounts":{(name):"hide"}}),
                serde_json::json!({"kind":"picked", "accounts":[name]}),
            ] {
                assert!(serde_json::from_value::<AccountsShown>(value).is_err());
            }
        }
        let shown: AccountsShown = serde_json::from_value(serde_json::json!({
            "mode_default":"show", "accounts":{"work_2-b":"hide"}
        }))
        .unwrap();
        let name = ClaudeAccountName::try_new("work_2-b".to_owned()).unwrap();
        assert_eq!(shown.visibility(&name), AccountVisibility::Hide);
    }
}
