//! The Ask home, the conversations' working directory: the persona Claude Code loads as its
//! `CLAUDE.md` and its project settings, which register `mimux ask context` as the
//! `UserPromptSubmit` hook and load the `CLAUDE.md` of a mounted project, whatever launcher starts
//! Claude Code. Mimux owns both and writes them before each conversation starts.

use std::{io, path::Path};

use crate::atomic_write::write_if_changed;

/// The Ask persona, written as `CLAUDE.md`.
pub const ASK_HOME_PERSONA: &str = include_str!("persona.md");
/// The conversations' Claude Code settings, written as `.claude/settings.json`.
pub const ASK_HOME_SETTINGS: &str = include_str!("settings.json");

/// Writes the persona and the settings into `home`, each only when the file differs.
pub fn write(home: &Path) -> io::Result<()> {
    write_if_changed(&home.join("CLAUDE.md"), ASK_HOME_PERSONA.as_bytes())?;
    write_if_changed(
        &home.join(".claude").join("settings.json"),
        ASK_HOME_SETTINGS.as_bytes(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Claude Code erases the prompt when a `UserPromptSubmit` hook exits 2, as a `mimux` that
    /// predates the subcommand does on its arguments, so the hook's status is discarded.
    #[test]
    fn the_settings_are_json_that_runs_the_context_hook_without_failing_the_prompt() {
        let settings: serde_json::Value = serde_json::from_str(ASK_HOME_SETTINGS).unwrap();
        assert_eq!(
            settings["hooks"]["UserPromptSubmit"][0]["hooks"][0]["command"],
            "mimux ask context || true"
        );
        assert_eq!(
            settings["env"]["CLAUDE_CODE_ADDITIONAL_DIRECTORIES_CLAUDE_MD"],
            "1"
        );
    }
}
