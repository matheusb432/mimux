//! The usage display choices native surfaces save in the pet's usage widget file on this machine.

use std::{
    fs::File,
    io::{self, Read as _},
    path::{Path, PathBuf},
};

use mimux_wire::usage_display::{
    AccountsShown, PET_STATE_DIRECTORY_NAME, PET_STATE_FILE_BYTES_MAX, USAGE_WIDGET_FILE_NAME,
    decode_pet_usage_display_choices,
};

/// `$XDG_STATE_HOME/mimux-pet/desk-usage.json`, under `~/.local/state` without a state home.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UsageDisplayFile {
    path: PathBuf,
}

impl UsageDisplayFile {
    #[must_use]
    pub fn from_environment() -> Option<Self> {
        let state_home = std::env::var_os("XDG_STATE_HOME")
            .filter(|path| !path.is_empty())
            .map(PathBuf::from)
            .or_else(|| {
                std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/state"))
            })?;
        Some(Self::in_state_home(&state_home))
    }

    #[must_use]
    pub fn in_state_home(state_home: &Path) -> Self {
        Self {
            path: state_home
                .join(PET_STATE_DIRECTORY_NAME)
                .join(USAGE_WIDGET_FILE_NAME),
        }
    }

    /// The saved account choice. A missing, oversized, or unreadable file shows every account,
    /// as it does on native surfaces.
    #[must_use]
    pub fn read_accounts_shown(&self) -> AccountsShown {
        read_text(&self.path)
            .ok()
            .flatten()
            .map_or_default(|text| decode_pet_usage_display_choices(&text).accounts_shown)
    }
}

fn read_text(path: &Path) -> io::Result<Option<String>> {
    let file = match File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    let mut text = String::new();
    file.take(PET_STATE_FILE_BYTES_MAX + 1)
        .read_to_string(&mut text)?;
    Ok((u64::try_from(text.len()).unwrap_or(u64::MAX) <= PET_STATE_FILE_BYTES_MAX).then_some(text))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "test setup and assertions")]

    use mimux_models::claude_usage::ClaudeAccountName;
    use mimux_wire::usage_display::AccountVisibility;

    use super::*;

    #[test]
    fn reads_the_saved_choice_and_shows_every_account_without_a_usable_file() {
        let state_home = tempfile::tempdir().unwrap();
        let file = UsageDisplayFile::in_state_home(state_home.path());
        let codex = ClaudeAccountName::try_new("codex".to_owned()).unwrap();
        assert_eq!(file.read_accounts_shown(), AccountsShown::default());

        let directory = state_home.path().join("mimux-pet");
        std::fs::create_dir(&directory).unwrap();
        let saved = r#"{"accounts_shown":{"mode_default":"show","accounts":{"codex":"hide"}}}"#;
        std::fs::write(directory.join("desk-usage.json"), saved).unwrap();
        assert_eq!(
            file.read_accounts_shown().visibility(&codex),
            AccountVisibility::Hide
        );

        let padding = " ".repeat(usize::try_from(PET_STATE_FILE_BYTES_MAX).unwrap());
        std::fs::write(
            directory.join("desk-usage.json"),
            format!("{saved}{padding}"),
        )
        .unwrap();
        assert_eq!(file.read_accounts_shown(), AccountsShown::default());
    }
}
