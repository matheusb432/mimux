//! Shared native usage display preferences, persisted in the pet’s widget state.

use std::collections::{BTreeMap, BTreeSet};

use mimux_models::claude_usage::{
    ClaudeAccountName, ClaudeAccountNameError, ClaudeAccountUsage, ClaudeUsage,
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Map, Value};

#[cfg(feature = "grpc")]
mod grpc;

#[cfg(feature = "grpc")]
pub use grpc::ShownUsage;

/// The pet's state directory under `$XDG_STATE_HOME`, which holds [`USAGE_WIDGET_FILE_NAME`].
pub const PET_STATE_DIRECTORY_NAME: &str = "mimux-pet";
/// The pet's usage widget file, which saves the shared choices beside the pet's own fields.
pub const USAGE_WIDGET_FILE_NAME: &str = "desk-usage.json";
/// Larger than any file the pet saves in its state directory.
pub const PET_STATE_FILE_BYTES_MAX: u64 = 4096;

/// The saved field holding [`AccountsShown`].
pub const ACCOUNTS_SHOWN_FIELD: &str = "accounts_shown";
/// The saved field holding [`SidebarUsageWindows`].
pub const SIDEBAR_WINDOWS_FIELD: &str = "sidebar_windows";
/// The saved field holding [`SidebarAgentRows`].
pub const AGENT_ROWS_FIELD: &str = "agent_rows";
/// The saved field holding [`SidebarSubagentMark`].
pub const SUBAGENT_MARK_FIELD: &str = "subagent_mark";
/// The saved fields every surface shares, which a writer replacing its own fields keeps.
pub const SHARED_FIELDS: [&str; 4] = [
    ACCOUNTS_SHOWN_FIELD,
    SIDEBAR_WINDOWS_FIELD,
    AGENT_ROWS_FIELD,
    SUBAGENT_MARK_FIELD,
];

/// The display choices native surfaces share through the pet's usage widget file.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UsageDisplayChoices {
    pub accounts_shown: AccountsShown,
    pub sidebar_windows: SidebarUsageWindows,
    pub agent_rows: SidebarAgentRows,
    pub subagent_mark: SidebarSubagentMark,
}

impl UsageDisplayChoices {
    /// Reads each choice from the saved fields; a missing or invalid one takes its default, so a
    /// choice a newer surface saved never resets the others.
    #[must_use]
    pub fn from_saved_fields(fields: &Map<String, Value>) -> Self {
        Self {
            accounts_shown: saved_field(fields, ACCOUNTS_SHOWN_FIELD),
            sidebar_windows: saved_field(fields, SIDEBAR_WINDOWS_FIELD),
            agent_rows: saved_field(fields, AGENT_ROWS_FIELD),
            subagent_mark: saved_field(fields, SUBAGENT_MARK_FIELD),
        }
    }
}

fn saved_field<T: DeserializeOwned + Default>(fields: &Map<String, Value>, name: &str) -> T {
    fields
        .get(name)
        .and_then(|value| T::deserialize(value).ok())
        .unwrap_or_default()
}

/// Which windows the Agents sidebar's usage line shows for each account; its popover shows both.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SidebarUsageWindows {
    /// The window closer to its limit, with its meter.
    #[default]
    Fuller,
    /// The week with its meter, and the 5-hour share faint before it.
    WeekWithFiveHour,
}

impl SidebarUsageWindows {
    pub const ALL: [Self; 2] = [Self::Fuller, Self::WeekWithFiveHour];

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Fuller => "Fuller window",
            Self::WeekWithFiveHour => "Week, 5h beside",
        }
    }
}

/// How much each agent's row in the Agents sidebar shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SidebarAgentRows {
    /// Every row shows its step and first task, and a row to review how its thread ended.
    #[default]
    Detailed,
    /// Calm rows without details.
    Compact,
}

impl SidebarAgentRows {
    pub const ALL: [Self; 2] = [Self::Detailed, Self::Compact];

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Detailed => "Detailed",
            Self::Compact => "Compact",
        }
    }
}

/// How an agent's row in the Agents sidebar marks the subagents running for it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SidebarSubagentMark {
    /// Small sparks circle the row's project icon, one for each subagent.
    #[default]
    Orbit,
    /// Small sparks follow the session's name, one for each subagent.
    Trail,
}

impl SidebarSubagentMark {
    pub const ALL: [Self; 2] = [Self::Orbit, Self::Trail];

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Orbit => "Orbiting sparks",
            Self::Trail => "Spark trail",
        }
    }
}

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

    /// Whether a surface shows `account`; "current" means the account has a usage sample.
    #[must_use]
    pub fn shows(&self, account: &ClaudeAccountUsage) -> bool {
        self.visibility(&account.account.name)
            .allows(matches!(account.usage, ClaudeUsage::Sampled { .. }))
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

/// Reads the shared choices from the pet's saved widget file, including older files; an unreadable
/// file takes every default.
#[must_use]
pub fn decode_pet_usage_display_choices(text: &str) -> UsageDisplayChoices {
    serde_json::from_str::<Map<String, Value>>(text)
        .map_or_default(|fields| UsageDisplayChoices::from_saved_fields(&fields))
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

    #[test]
    fn an_invalid_choice_takes_its_default_and_keeps_the_others() {
        let name = ClaudeAccountName::try_new("work".to_owned()).unwrap();
        let choices = decode_pet_usage_display_choices(
            r#"{"accounts_shown":{"mode_default":"show","accounts":{"work":"hide"}},
                "sidebar_windows":"from-a-newer-mimux","agent_rows":"compact"}"#,
        );
        assert_eq!(
            choices.accounts_shown.visibility(&name),
            AccountVisibility::Hide
        );
        assert_eq!(choices.sidebar_windows, SidebarUsageWindows::Fuller);
        assert_eq!(choices.agent_rows, SidebarAgentRows::Compact);

        let choices = decode_pet_usage_display_choices(
            r#"{"accounts_shown":{"kind":"unknown"},"sidebar_windows":"week-with-five-hour",
                "agent_rows":"from-a-newer-mimux"}"#,
        );
        assert_eq!(choices.accounts_shown, AccountsShown::default());
        assert_eq!(
            choices.sidebar_windows,
            SidebarUsageWindows::WeekWithFiveHour
        );
        assert_eq!(choices.agent_rows, SidebarAgentRows::Detailed);
        assert_eq!(
            decode_pet_usage_display_choices("not json"),
            UsageDisplayChoices::default()
        );
    }
}
