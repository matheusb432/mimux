use mimux_models::claude_usage::{ClaudeAccountName, ClaudeAccountUsage, ClaudeUsageSnapshot};

use super::{AccountVisibility, AccountsShown};
use crate::{DecodeModelError, pb};

/// The server's usage stream as a surface shows it: every account's usage, with the shared choice
/// of which accounts to show.
#[derive(Clone, Debug, PartialEq)]
pub struct ShownUsage {
    pub usage: ClaudeUsageSnapshot,
    pub accounts_shown: AccountsShown,
}

impl ShownUsage {
    pub fn shown_accounts(&self) -> impl Iterator<Item = &ClaudeAccountUsage> {
        self.usage
            .accounts
            .iter()
            .filter(|account| self.accounts_shown.shows(account))
    }

    #[must_use]
    pub fn encode(
        usage: &ClaudeUsageSnapshot,
        accounts_shown: &AccountsShown,
    ) -> pb::WatchUsageResponse {
        pb::WatchUsageResponse {
            accounts_shown: Some(pb::UsageAccountsShown::from(accounts_shown)),
            ..pb::WatchUsageResponse::from(usage)
        }
    }
}

impl TryFrom<pb::WatchUsageResponse> for ShownUsage {
    type Error = DecodeModelError;

    fn try_from(mut response: pb::WatchUsageResponse) -> Result<Self, Self::Error> {
        let accounts_shown = response
            .accounts_shown
            .take()
            .map(AccountsShown::try_from)
            .transpose()?
            .unwrap_or_default();
        Ok(Self {
            usage: ClaudeUsageSnapshot::try_from(response)?,
            accounts_shown,
        })
    }
}

impl From<&AccountsShown> for pb::UsageAccountsShown {
    fn from(shown: &AccountsShown) -> Self {
        Self {
            default_visibility: encode_visibility(shown.mode_default).into(),
            accounts: shown
                .accounts
                .iter()
                .map(|(name, visibility)| (name.to_string(), encode_visibility(*visibility).into()))
                .collect(),
        }
    }
}

impl TryFrom<pb::UsageAccountsShown> for AccountsShown {
    type Error = DecodeModelError;

    fn try_from(shown: pb::UsageAccountsShown) -> Result<Self, Self::Error> {
        Ok(Self {
            mode_default: decode_visibility(shown.default_visibility),
            accounts: shown
                .accounts
                .into_iter()
                .map(|(name, visibility)| {
                    let name = ClaudeAccountName::try_new(name)
                        .map_err(|_| DecodeModelError::InvalidField("accounts_shown.accounts"))?;
                    Ok((name, decode_visibility(visibility)))
                })
                .collect::<Result<_, DecodeModelError>>()?,
        })
    }
}

const fn encode_visibility(visibility: AccountVisibility) -> pb::UsageAccountVisibility {
    match visibility {
        AccountVisibility::Show => pb::UsageAccountVisibility::Show,
        AccountVisibility::Hide => pb::UsageAccountVisibility::Hide,
        AccountVisibility::OnlyWhenCurrent => pb::UsageAccountVisibility::OnlyWhenCurrent,
    }
}

/// A visibility this version does not know shows the account.
fn decode_visibility(value: i32) -> AccountVisibility {
    match pb::UsageAccountVisibility::try_from(value) {
        Ok(pb::UsageAccountVisibility::Hide) => AccountVisibility::Hide,
        Ok(pb::UsageAccountVisibility::OnlyWhenCurrent) => AccountVisibility::OnlyWhenCurrent,
        Ok(pb::UsageAccountVisibility::Show | pb::UsageAccountVisibility::Unspecified) | Err(_) => {
            AccountVisibility::Show
        }
    }
}

#[cfg(test)]
mod tests {
    use mimux_models::{
        agents::{AgentHarness, ClaudeHome},
        claude_usage::{ClaudeAccount, ClaudeUsage},
    };

    use super::*;

    fn name(text: &str) -> ClaudeAccountName {
        ClaudeAccountName::try_new(text.to_owned()).unwrap()
    }

    fn snapshot(names: &[&str]) -> ClaudeUsageSnapshot {
        ClaudeUsageSnapshot {
            accounts: names
                .iter()
                .map(|account| ClaudeAccountUsage {
                    account: ClaudeAccount {
                        name: name(account),
                        home: ClaudeHome::try_new(format!("/home/ana/.{account}")).unwrap(),
                        harness: AgentHarness::ClaudeCode,
                    },
                    usage: ClaudeUsage::Pending,
                })
                .collect(),
        }
    }

    fn shown_names(usage: &ShownUsage) -> Vec<String> {
        usage
            .shown_accounts()
            .map(|account| account.account.name.to_string())
            .collect()
    }

    #[test]
    fn the_shared_choice_crosses_the_stream_with_the_usage() {
        let accounts_shown = AccountsShown {
            mode_default: AccountVisibility::OnlyWhenCurrent,
            accounts: [(name("main"), AccountVisibility::Show)].into(),
        }
        .with_visibility(name("codex"), AccountVisibility::Hide);
        let usage = snapshot(&["main", "codex", "lab"]);

        let decoded = ShownUsage::try_from(ShownUsage::encode(&usage, &accounts_shown)).unwrap();

        assert_eq!(
            decoded,
            ShownUsage {
                usage,
                accounts_shown
            }
        );
        assert_eq!(shown_names(&decoded), ["main"]);
    }

    #[test]
    fn an_older_server_or_an_unknown_visibility_shows_the_account() {
        let usage = snapshot(&["main", "codex"]);
        let mut response = pb::WatchUsageResponse::from(&usage);
        assert_eq!(
            shown_names(&ShownUsage::try_from(response.clone()).unwrap()),
            ["main", "codex"]
        );

        response.accounts_shown = Some(pb::UsageAccountsShown {
            default_visibility: pb::UsageAccountVisibility::Hide.into(),
            accounts: [("codex".to_owned(), 99)].into(),
        });
        assert_eq!(
            shown_names(&ShownUsage::try_from(response).unwrap()),
            ["codex"]
        );
    }
}
