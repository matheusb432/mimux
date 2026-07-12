//! Claude Code's live-session registry: `~/.claude/sessions/<pid>.json`, one
//! file per running `claude` process, holding `sessionId` and the derived (or
//! user-set) session title in `name`. The registry is live-only — files vanish
//! when the process exits — so callers (the hook) must capture titles while
//! the session runs. Pure parsing is split from the dir-reading shell per the
//! functional-core convention.

use std::path::{Path, PathBuf};

use application::ports::TitleRegistry;

/// The production [`TitleRegistry`]: resolves titles from Claude's
/// live-session registry dir (`None` when no home dir resolved — every
/// lookup misses).
#[derive(Debug, Clone)]
pub struct ClaudeTitles {
    pub dir: Option<PathBuf>,
}

impl TitleRegistry for ClaudeTitles {
    fn title_for(&self, session_id: &str) -> Option<String> {
        self.dir
            .as_deref()
            .and_then(|d| lookup_title(d, session_id))
    }
}

/// Finds the non-empty `name` of the entry whose `sessionId` matches, given
/// the raw JSON contents of registry files. Malformed entries are skipped —
/// the registry is Claude's private format and must never break the hook.
pub fn title_in_entries<I, S>(entries: I, session_id: &str) -> Option<String>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    entries.into_iter().find_map(|raw| {
        let v: serde_json::Value = serde_json::from_str(raw.as_ref()).ok()?;
        if v["sessionId"].as_str() != Some(session_id) {
            return None;
        }
        v["name"]
            .as_str()
            .filter(|n| !n.is_empty())
            .map(str::to_string)
    })
}

/// Dir-reading shell: feeds every `*.json` in `dir` through
/// [`title_in_entries`]. Missing/unreadable dir or files mean `None`.
pub fn lookup_title(dir: &Path, session_id: &str) -> Option<String> {
    let entries = std::fs::read_dir(dir).ok()?;
    let contents = entries
        .filter_map(std::result::Result::ok)
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .filter_map(|p| std::fs::read_to_string(p).ok());
    title_in_entries(contents, session_id)
}

/// The registry dir: `$CLAUDE_CONFIG_DIR/sessions`, defaulting to
/// `~/.claude/sessions`. `None` only on a platform with no resolvable home.
pub fn default_dir() -> Option<PathBuf> {
    match std::env::var_os("CLAUDE_CONFIG_DIR") {
        Some(dir) => Some(PathBuf::from(dir).join("sessions")),
        None => dirs::home_dir().map(|h| h.join(".claude").join("sessions")),
    }
}

#[cfg(test)]
mod tests {
    use tempfile::tempdir;

    use super::*;

    const ENTRY: &str = r#"{"pid":2382072,"sessionId":"5c1b3c47","cwd":"/repo","name":"mobile-app-frontend-ui-mockups","nameSource":"derived","status":"busy"}"#;

    #[test]
    fn finds_the_name_of_the_matching_session() {
        let other = r#"{"sessionId":"deadbeef","name":"other-session"}"#;
        assert_eq!(
            title_in_entries([other, ENTRY], "5c1b3c47"),
            Some("mobile-app-frontend-ui-mockups".to_string())
        );
    }

    #[test]
    fn no_match_when_the_session_id_differs() {
        assert_eq!(title_in_entries([ENTRY], "not-there"), None);
    }

    #[test]
    fn absent_or_empty_name_yields_none() {
        let unnamed = r#"{"sessionId":"5c1b3c47","status":"busy"}"#;
        let empty = r#"{"sessionId":"5c1b3c47","name":""}"#;
        assert_eq!(title_in_entries([unnamed], "5c1b3c47"), None);
        assert_eq!(title_in_entries([empty], "5c1b3c47"), None);
    }

    #[test]
    fn malformed_entries_are_skipped_not_fatal() {
        assert_eq!(
            title_in_entries(["not json", ENTRY], "5c1b3c47"),
            Some("mobile-app-frontend-ui-mockups".to_string())
        );
    }

    #[test]
    fn lookup_title_reads_json_files_in_the_dir() {
        let dir = tempdir().unwrap();
        std::fs::write(dir.path().join("123.json"), ENTRY).unwrap();
        std::fs::write(dir.path().join("junk.txt"), "ignored").unwrap();
        assert_eq!(
            lookup_title(dir.path(), "5c1b3c47"),
            Some("mobile-app-frontend-ui-mockups".to_string())
        );
        assert_eq!(lookup_title(dir.path(), "other"), None);
    }

    #[test]
    fn lookup_title_on_a_missing_dir_is_none() {
        assert_eq!(lookup_title(Path::new("/nonexistent-xyz"), "x"), None);
    }
}
