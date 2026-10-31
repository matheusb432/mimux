//! The Claude and Codex accounts whose usage the server fetches, listed as `usage.accounts` in
//! the user's `config.toml`.

use std::{
    io,
    path::{Component, Path, PathBuf},
};

use mimux_models::{
    agents::{AgentHarness, ClaudeHome},
    claude_usage::{CLAUDE_ACCOUNTS_LISTED_MAX, ClaudeAccount, ClaudeAccountName},
};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum ClaudeAccountsConfigError {
    #[error("reading `{}`", path.display())]
    Read {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
    #[error("`{}` is not valid TOML: {detail}", path.display())]
    Syntax { path: PathBuf, detail: String },
    #[error("`usage.accounts` in `{}` {detail}", path.display())]
    Invalid { path: PathBuf, detail: String },
}

/// Reads the listed accounts in configuration order; a missing file or list names none. A home
/// under `~/` resolves in the user's home directory.
pub fn read(path: &Path) -> Result<Vec<ClaudeAccount>, ClaudeAccountsConfigError> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(source) => {
            return Err(ClaudeAccountsConfigError::Read {
                path: path.to_owned(),
                source,
            });
        }
    };
    let document = text.parse::<toml_edit::DocumentMut>().map_err(|error| {
        ClaudeAccountsConfigError::Syntax {
            path: path.to_owned(),
            detail: error.to_string(),
        }
    })?;
    parse(&document, dirs::home_dir().as_deref()).map_err(|detail| {
        ClaudeAccountsConfigError::Invalid {
            path: path.to_owned(),
            detail,
        }
    })
}

fn parse(
    document: &toml_edit::DocumentMut,
    home_directory: Option<&Path>,
) -> Result<Vec<ClaudeAccount>, String> {
    const NOT_A_LIST: &str = "must be an array of tables with a `name` and a `home`";
    let Some(accounts) = document
        .get("usage")
        .and_then(|usage| usage.get("accounts"))
    else {
        return Ok(Vec::new());
    };
    let accounts = accounts
        .as_array_of_tables()
        .ok_or_else(|| NOT_A_LIST.to_owned())?;
    if accounts.len() > CLAUDE_ACCOUNTS_LISTED_MAX {
        return Err(format!(
            "lists more than {CLAUDE_ACCOUNTS_LISTED_MAX} accounts"
        ));
    }
    let mut parsed: Vec<ClaudeAccount> = Vec::with_capacity(accounts.len());
    for account in accounts {
        let field = |key| {
            account
                .get(key)
                .and_then(toml_edit::Item::as_str)
                .ok_or_else(|| NOT_A_LIST.to_owned())
        };
        let name = field("name")?;
        let name = ClaudeAccountName::try_new(name.to_owned())
            .map_err(|error| format!("names `{name}`, but {error}"))?;
        let home = field("home")?;
        let home = resolve_home(home, home_directory).ok_or_else(|| {
            format!("gives `{home}` as a home, which is not absolute or under `~/`")
        })?;
        if parsed.iter().any(|listed| listed.name == name) {
            return Err(format!("names `{name}` twice"));
        }
        if parsed.iter().any(|listed| listed.home == home) {
            return Err(format!("lists `{home}` twice"));
        }
        let harness = match account.get("harness").map(|item| item.as_str()) {
            None | Some(Some("claude")) => AgentHarness::ClaudeCode,
            Some(Some("codex")) => AgentHarness::Codex,
            Some(_) => {
                return Err(format!(
                    "gives `{name}` a `harness` other than \"claude\" or \"codex\""
                ));
            }
        };
        parsed.push(ClaudeAccount {
            name,
            home,
            harness,
        });
    }
    Ok(parsed)
}

/// The home spelled one way, as `CLAUDE_CONFIG_DIR` would name it, so a session reporting it
/// finds its account.
fn resolve_home(home: &str, home_directory: Option<&Path>) -> Option<ClaudeHome> {
    let path = match home.strip_prefix("~/") {
        Some(relative) => home_directory?.join(relative),
        None => PathBuf::from(home),
    };
    if !path.is_absolute()
        || path
            .components()
            .any(|component| matches!(component, Component::ParentDir))
    {
        return None;
    }
    let normalized: PathBuf = path.components().collect();
    ClaudeHome::try_new(normalized.to_str()?.to_owned()).ok()
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "test setup and assertions")]
mod tests {
    use super::*;

    fn accounts(text: &str) -> Result<Vec<(String, String)>, String> {
        parse(&text.parse().unwrap(), Some(Path::new("/home/ana"))).map(|accounts| {
            accounts
                .into_iter()
                .map(|account| (account.name.to_string(), account.home.to_string()))
                .collect()
        })
    }

    #[test]
    fn accounts_keep_configuration_order_with_homes_resolved() {
        assert_eq!(accounts("").unwrap(), []);
        assert_eq!(
            accounts(
                "[[usage.accounts]]\nname = \"main\"\nhome = \"~/.claude\"\n\n\
                 [[usage.accounts]]\nname = \"alt\"\nhome = \"/home/ana//.claude-alt/\"\n"
            )
            .unwrap(),
            [
                ("main".to_owned(), "/home/ana/.claude".to_owned()),
                ("alt".to_owned(), "/home/ana/.claude-alt".to_owned()),
            ]
        );
    }

    #[test]
    fn an_account_names_its_harness_and_defaults_to_claude() {
        let harnesses = |text: &str| {
            parse(&text.parse().unwrap(), Some(Path::new("/home/ana"))).map(|accounts| {
                accounts
                    .into_iter()
                    .map(|account| account.harness)
                    .collect()
            })
        };
        assert_eq!(
            harnesses(
                "[[usage.accounts]]\nname = \"main\"\nhome = \"~/.claude\"\n\n\
                 [[usage.accounts]]\nname = \"codex\"\nhome = \"~/.codex\"\nharness = \"codex\"\n"
            ),
            Ok(vec![AgentHarness::ClaudeCode, AgentHarness::Codex])
        );
        assert!(
            harnesses("[[usage.accounts]]\nname = \"g\"\nhome = \"~/.g\"\nharness = \"gemini\"\n")
                .is_err()
        );
    }

    #[test]
    fn malformed_repeated_or_too_many_accounts_are_rejected() {
        let entry = |name: &str, home: &str| {
            format!("[[usage.accounts]]\nname = \"{name}\"\nhome = \"{home}\"\n")
        };
        let five: String = (0..5)
            .map(|index| entry(&format!("a{index}"), &format!("~/.c{index}")))
            .collect();
        for text in [
            "[usage]\naccounts = \"main\"\n".to_owned(),
            "[[usage.accounts]]\nname = \"main\"\n".to_owned(),
            entry("-main", "~/.claude"),
            entry("main", ".claude"),
            entry("main", "~/../.claude"),
            entry("main", "~/.claude") + &entry("main", "~/.claude-alt"),
            entry("main", "~/.claude") + &entry("alt", "/home/ana/.claude/"),
            five,
        ] {
            assert!(accounts(&text).is_err(), "{text}");
        }
    }

    #[test]
    fn a_missing_file_lists_none_and_a_broken_one_is_an_error() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("config.toml");
        assert_eq!(read(&path).unwrap(), Vec::<ClaudeAccount>::new());

        std::fs::write(&path, "[usage\n").unwrap();
        assert!(matches!(
            read(&path),
            Err(ClaudeAccountsConfigError::Syntax { .. })
        ));
        std::fs::write(
            &path,
            "[[usage.accounts]]\nname = \"-main\"\nhome = \"/c\"\n",
        )
        .unwrap();
        assert!(matches!(
            read(&path),
            Err(ClaudeAccountsConfigError::Invalid { .. })
        ));
    }
}
