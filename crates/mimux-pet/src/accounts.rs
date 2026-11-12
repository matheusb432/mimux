//! The Claude and Codex accounts whose usage the server reports, as Clawd names them.

pub use mimux_models::agents::{AgentHarness, ClaudeHome};
use mimux_models::claude_usage::{ClaudeAccount, ClaudeAccountName, ClaudeAccountNameError};
use serde::{Deserialize, Serialize};

/// What the widget and menu call an account: short, so a row stays narrow.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct AccountName(ClaudeAccountName);

impl AccountName {
    pub fn parse(text: &str) -> Option<Self> {
        Self::try_from(text.to_owned()).ok()
    }

    pub fn as_str(&self) -> &str {
        self.0.as_ref()
    }
}

impl AsRef<ClaudeAccountName> for AccountName {
    fn as_ref(&self) -> &ClaudeAccountName {
        &self.0
    }
}

impl TryFrom<String> for AccountName {
    type Error = ClaudeAccountNameError;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        ClaudeAccountName::try_new(text).map(Self)
    }
}

impl From<AccountName> for String {
    fn from(name: AccountName) -> Self {
        name.0.to_string()
    }
}

impl From<AccountName> for ClaudeAccountName {
    fn from(name: AccountName) -> Self {
        name.0
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Account {
    pub name: AccountName,
    /// The Claude home, or the Codex account's `CODEX_HOME`.
    pub home: ClaudeHome,
    pub harness: AgentHarness,
}

impl Account {
    pub fn from_server(account: &ClaudeAccount) -> Self {
        Self {
            name: AccountName(account.name.clone()),
            home: account.home.clone(),
            harness: account.harness,
        }
    }
}
