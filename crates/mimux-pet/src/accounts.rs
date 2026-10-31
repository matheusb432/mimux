//! The Claude and Codex accounts whose usage the server reports, as Clawd names them.

use std::path::{Path, PathBuf};

pub use mimux_models::agents::{AgentHarness, ClaudeHome};
use mimux_models::claude_usage::{ClaudeAccount, ClaudeAccountName, ClaudeAccountNameError};
use serde::{Deserialize, Serialize};

const DEFAULT_HOME_DIRECTORY_NAME: &str = ".claude";
/// What a Codex session's row calls its account while the server reports no Codex account.
const CODEX_ACCOUNT_NAME: &str = "codex";

/// What the widget and the dashboard call an account: short, so a row stays narrow.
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

pub fn home_directory() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .filter(|path| !path.is_empty())
        .map(PathBuf::from)
}

/// The home Claude Code uses without `CLAUDE_CONFIG_DIR`.
pub fn default_home_in(home_directory: &Path) -> Option<ClaudeHome> {
    let path = home_directory.join(DEFAULT_HOME_DIRECTORY_NAME);
    ClaudeHome::try_new(path.to_str()?.to_owned()).ok()
}

/// `path` as the user would type it, under `~` when it is inside `home_directory`.
pub fn display_under_home(path: &Path, home_directory: Option<&Path>) -> String {
    match home_directory.and_then(|home| path.strip_prefix(home).ok()) {
        Some(relative) if relative.as_os_str().is_empty() => "~".to_owned(),
        Some(relative) => format!("~/{}", relative.display()),
        None => path.display().to_string(),
    }
}

pub fn display_home(home: &ClaudeHome, home_directory: Option<&Path>) -> String {
    display_under_home(Path::new(home.as_ref()), home_directory)
}

/// The home directory's own name without its leading dot, which tells an unlisted home apart.
fn short_name(home: &ClaudeHome) -> String {
    let name = Path::new(home.as_ref())
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let name = name.trim_start_matches('.');
    if name.is_empty() {
        home.to_string()
    } else {
        name.to_owned()
    }
}

/// What a session's row calls its account: the server's name for the home it reports, or that
/// home's own name when the server does not report it; a Codex session's is the Codex account,
/// else `codex`. `None` when there is a single account and the session is on it, so a lone
/// account goes unnamed.
pub fn session_account_name(
    accounts: &[Account],
    harness: AgentHarness,
    reported: Option<&ClaudeHome>,
    home_directory: Option<&Path>,
) -> Option<String> {
    if harness == AgentHarness::Codex {
        return match accounts
            .iter()
            .find(|account| account.harness == AgentHarness::Codex)
        {
            Some(_) if accounts.len() == 1 => None,
            Some(account) => Some(account.name.as_str().to_owned()),
            None => Some(CODEX_ACCOUNT_NAME.to_owned()),
        };
    }
    let home = match (reported, home_directory) {
        (Some(home), _) => home.clone(),
        (None, Some(home_directory)) => default_home_in(home_directory)?,
        (None, None) => return None,
    };
    match accounts.iter().find(|account| account.home == home) {
        Some(_) if accounts.len() == 1 => None,
        Some(account) => Some(account.name.as_str().to_owned()),
        None => Some(short_name(&home)),
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "test setup and assertions")]
mod tests {
    use super::*;

    const CLAUDE: AgentHarness = AgentHarness::ClaudeCode;

    fn home(path: &str) -> ClaudeHome {
        ClaudeHome::try_new(path.to_owned()).unwrap()
    }

    fn account(name: &str, path: &str) -> Account {
        Account {
            name: AccountName::parse(name).unwrap(),
            home: home(path),
            harness: AgentHarness::ClaudeCode,
        }
    }

    #[test]
    fn account_names_are_short_plain_words() {
        assert!(AccountName::parse("main").is_some());
        assert!(AccountName::parse("work_2-b").is_some());
        assert!(AccountName::parse("").is_none());
        assert!(AccountName::parse("-alt").is_none());
        assert!(AccountName::parse("alt account").is_none());
        assert!(AccountName::parse(&"a".repeat(ClaudeAccountName::CHARS_MAX + 1)).is_none());
    }

    #[test]
    fn a_lone_account_goes_unnamed_and_an_unlisted_home_goes_by_its_directory() {
        let home_directory = Some(Path::new("/home/ana"));
        let main = account("main", "/home/ana/.claude");
        let alt = account("alt", "/home/ana/.claude-alt");
        let work = home("/home/ana/.claude-wrk");

        assert_eq!(
            session_account_name(std::slice::from_ref(&main), CLAUDE, None, home_directory),
            None
        );
        let both = [main, alt];
        assert_eq!(
            session_account_name(&both, CLAUDE, None, home_directory).as_deref(),
            Some("main")
        );
        assert_eq!(
            session_account_name(
                &both,
                CLAUDE,
                Some(&home("/home/ana/.claude-alt")),
                home_directory
            )
            .as_deref(),
            Some("alt")
        );
        assert_eq!(
            session_account_name(&both, CLAUDE, Some(&work), home_directory).as_deref(),
            Some("claude-wrk")
        );
    }

    #[test]
    fn a_codex_session_goes_by_the_codex_account_whatever_its_home() {
        let home_directory = Some(Path::new("/home/ana"));
        let main = account("main", "/home/ana/.claude");
        let codex = Account {
            harness: AgentHarness::Codex,
            ..account("gpt", "/home/ana/.codex")
        };

        assert_eq!(
            session_account_name(
                std::slice::from_ref(&main),
                AgentHarness::Codex,
                None,
                home_directory
            )
            .as_deref(),
            Some("codex")
        );
        assert_eq!(
            session_account_name(&[main, codex], AgentHarness::Codex, None, home_directory)
                .as_deref(),
            Some("gpt")
        );
    }

    #[test]
    fn a_home_reads_under_the_users_home_when_it_is_there() {
        let home_directory = Some(Path::new("/home/ana"));

        assert_eq!(
            display_home(&home("/home/ana/.claude-alt"), home_directory),
            "~/.claude-alt"
        );
        assert_eq!(
            display_home(&home("/srv/claude"), home_directory),
            "/srv/claude"
        );
    }
}
