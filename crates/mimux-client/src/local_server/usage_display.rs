//! Account display choices shared by native surfaces with the pet's saved widget.

use std::{
    fs::File,
    io::Read,
    path::{Path, PathBuf},
};

use mimux_wire::usage_display::{AccountsShown, decode_pet_accounts_shown};

const FILE_BYTES_MAX: u64 = 4096;

/// Reads the pet's existing account choices. Missing or invalid preferences show every account.
/// Re-read on refresh so settings changes apply without a new server usage snapshot.
#[must_use]
pub fn accounts_shown() -> AccountsShown {
    state_home()
        .and_then(|home| read_in(&home))
        .unwrap_or_default()
}

fn state_home() -> Option<PathBuf> {
    std::env::var_os("XDG_STATE_HOME")
        .filter(|path| !path.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/state")))
}

fn read_in(state_home: &Path) -> Option<AccountsShown> {
    let current = state_home.join("mimux-pet");
    let directory = if current.try_exists().ok()? {
        current
    } else {
        state_home.join("clawd-stage")
    };
    let mut text = String::new();
    File::open(directory.join("desk-usage.json"))
        .ok()?
        .take(FILE_BYTES_MAX + 1)
        .read_to_string(&mut text)
        .ok()?;
    if text.len() as u64 > FILE_BYTES_MAX {
        return None;
    }
    decode_pet_accounts_shown(&text).ok()
}

#[cfg(test)]
mod tests {
    use mimux_wire::usage_display::AccountVisibility;

    use super::*;

    fn name(text: &str) -> mimux_models::claude_usage::ClaudeAccountName {
        mimux_models::claude_usage::ClaudeAccountName::try_new(text.to_owned()).unwrap()
    }

    #[test]
    fn reads_live_choices_and_only_uses_legacy_before_current_directory_exists()
    -> std::io::Result<()> {
        let home = tempfile::tempdir()?;
        let legacy = home.path().join("clawd-stage");
        std::fs::create_dir(&legacy)?;
        std::fs::write(
            legacy.join("desk-usage.json"),
            r#"{"accounts_shown":{"kind":"picked","accounts":["work"]}}"#,
        )?;
        assert_eq!(
            read_in(home.path()).unwrap().visibility(&name("main")),
            AccountVisibility::Hide
        );
        let current = home.path().join("mimux-pet");
        std::fs::create_dir(&current)?;
        assert!(read_in(home.path()).is_none());
        let path = current.join("desk-usage.json");
        std::fs::write(
            &path,
            r#"{"accounts_shown":{"mode_default":"show","accounts":{"work":"only-when-current"}}}"#,
        )?;
        assert_eq!(
            read_in(home.path()).unwrap().visibility(&name("work")),
            AccountVisibility::OnlyWhenCurrent
        );
        std::fs::write(&path, r#"{"accounts_shown":{"kind":"all"}}"#)?;
        assert_eq!(
            read_in(home.path()).unwrap().visibility(&name("work")),
            AccountVisibility::Show
        );
        std::fs::write(&path, "invalid")?;
        assert!(read_in(home.path()).is_none());
        std::fs::write(&path, vec![b' '; 4097])?;
        assert!(read_in(home.path()).is_none());
        Ok(())
    }
}
