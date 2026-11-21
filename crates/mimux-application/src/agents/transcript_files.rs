//! The transcript files the index reads: account homes, the files in them, and the complete
//! lines appended to them.

use std::path::{Path, PathBuf};

use mimux_models::{
    agents::{
        AgentHarness,
        transcripts::{TranscriptAccount, TranscriptLine, TranscriptSessionId},
    },
    claude_usage::{ClaudeAccount, ClaudeAccountName},
};
use mimux_wire::agents::transcript_line::{ClaudeSubagentMeta, CodexSessionIndexEntry};
use thiserror::Error;

/// Bounds the bytes of complete lines one read returns, past a first line that alone is longer.
pub const TRANSCRIPT_READ_BYTES_MAX: u64 = 4 * 1024 * 1024;
/// Bounds the files one home lists.
pub const TRANSCRIPT_FILES_LISTED_MAX: usize = 100_000;
const DEFAULT_ACCOUNT_NAMES: [&str; 2] = ["main", "default"];

/// An account's home directory and the account it stores.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TranscriptHome {
    pub account: TranscriptAccount,
    pub path: PathBuf,
}

/// A home beside the default ones, such as `~/.claude-wrk` with its `projects` or `~/.codex-alt`
/// with its `sessions`, and the suffix that names its account.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DiscoveredTranscriptHome {
    pub harness: AgentHarness,
    pub path: PathBuf,
    pub suffix: String,
}

/// Where the homes come from: the configured accounts, each harness's default home, and the
/// user's home directory, where other homes are discovered.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TranscriptHomeSources {
    pub configured: Vec<ClaudeAccount>,
    pub claude_default: Option<PathBuf>,
    pub codex_default: Option<PathBuf>,
    pub home_directory: PathBuf,
}

/// The homes to read, each once: configured accounts by their names, the default homes as
/// `main`, then discovered homes by their suffixes. A home whose name its harness already uses
/// is left out.
#[must_use]
pub fn resolve_transcript_homes(
    sources: &TranscriptHomeSources,
    discovered: Vec<DiscoveredTranscriptHome>,
) -> Vec<TranscriptHome> {
    let mut homes: Vec<TranscriptHome> = Vec::new();
    let mut add =
        |harness: AgentHarness, path: PathBuf, names: &mut dyn Iterator<Item = String>| {
            if homes.iter().any(|home| home.path == path) {
                return;
            }
            let name = names
                .filter_map(|name| ClaudeAccountName::try_new(name).ok())
                .find(|name| {
                    !homes
                        .iter()
                        .any(|home| home.account.harness == harness && home.account.name == *name)
                });
            if let Some(name) = name {
                homes.push(TranscriptHome {
                    account: TranscriptAccount { harness, name },
                    path,
                });
            }
        };
    for account in &sources.configured {
        add(
            account.harness,
            PathBuf::from(account.home.as_ref()),
            &mut std::iter::once(account.name.to_string()),
        );
    }
    let defaults = [
        (AgentHarness::ClaudeCode, &sources.claude_default),
        (AgentHarness::Codex, &sources.codex_default),
    ];
    for (harness, path) in defaults {
        if let Some(path) = path {
            add(
                harness,
                path.clone(),
                &mut DEFAULT_ACCOUNT_NAMES.iter().map(|name| (*name).to_owned()),
            );
        }
    }
    for home in discovered {
        add(home.harness, home.path, &mut std::iter::once(home.suffix));
    }
    homes
}

/// An absolute transcript path in UTF-8, as the index stores it.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct TranscriptFilePath(PathBuf);

#[derive(Clone, Debug, Error, Eq, PartialEq)]
#[error("transcript paths are absolute UTF-8 paths: {}", path.display())]
pub struct TranscriptFilePathError {
    path: PathBuf,
}

impl TranscriptFilePath {
    pub fn try_new(path: PathBuf) -> Result<Self, TranscriptFilePathError> {
        if path.is_absolute() && path.to_str().is_some() {
            Ok(Self(path))
        } else {
            Err(TranscriptFilePathError { path })
        }
    }

    #[must_use]
    pub fn as_path(&self) -> &Path {
        &self.0
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        self.0.to_str().unwrap_or_default()
    }
}

/// What tells one file from another that later takes its path: its inode, or its equivalent
/// where the platform has none. The device is left out because a btrfs subvolume's device number
/// can change between mounts.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct TranscriptFileIdentity {
    pub inode: u64,
}

/// What a transcript file holds, as its place in the home tells.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum TranscriptFileRole {
    /// `projects/<slug>/<session>.jsonl`.
    ClaudeSession { session: TranscriptSessionId },
    /// `projects/<slug>/<parent>/subagents/agent-<agent>.jsonl`, with the `.meta.json` beside it
    /// when there is one.
    ClaudeSubagent {
        parent: TranscriptSessionId,
        agent: TranscriptSessionId,
        meta: Option<TranscriptFilePath>,
    },
    /// `sessions/YYYY/MM/DD/rollout-<time>-<thread>.jsonl`, or `archived_sessions/` once
    /// archived, with the thread its name gives.
    CodexRollout {
        session: Option<TranscriptSessionId>,
    },
    /// `session_index.jsonl`, which names threads.
    CodexSessionIndex,
}

impl TranscriptFileRole {
    #[must_use]
    pub const fn harness(&self) -> AgentHarness {
        match self {
            Self::ClaudeSession { .. } | Self::ClaudeSubagent { .. } => AgentHarness::ClaudeCode,
            Self::CodexRollout { .. } | Self::CodexSessionIndex => AgentHarness::Codex,
        }
    }
}

/// A file as a listing found it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TranscriptFileEntry {
    pub path: TranscriptFilePath,
    pub account: TranscriptAccount,
    pub role: TranscriptFileRole,
    pub size: u64,
    pub identity: TranscriptFileIdentity,
    /// The last modification, in nanoseconds since the Unix epoch.
    pub modified_at_ns: i64,
}

/// The files a home holds, and whether that is all of them: a listing that reached a bound
/// leaves files out.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct TranscriptHomeListing {
    pub files: Vec<TranscriptFileEntry>,
    pub complete: bool,
}

/// The complete lines after an offset, parsed, and the offset after the last of them.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct TranscriptLinesRead {
    pub lines: Vec<TranscriptLine>,
    /// Lines that were not records the parser reads, or too long to read.
    pub unreadable: u64,
    pub end_offset: u64,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct TranscriptSessionIndexRead {
    pub entries: Vec<CodexSessionIndexEntry>,
    pub unreadable: u64,
    pub end_offset: u64,
}

/// Reads homes and transcripts. A trailing line without its newline is still being written, so
/// reads stop before it; each read returns at most [`TRANSCRIPT_READ_BYTES_MAX`] bytes of lines
/// past its first.
#[allow(async_fn_in_trait)]
pub trait TranscriptFiles: Send + Sync + 'static {
    async fn discover_homes(
        &self,
        home_directory: &Path,
    ) -> anyhow::Result<Vec<DiscoveredTranscriptHome>>;

    /// At most [`TRANSCRIPT_FILES_LISTED_MAX`] files; a missing home lists none, completely.
    async fn list_files(&self, home: &TranscriptHome) -> anyhow::Result<TranscriptHomeListing>;

    async fn read_lines(
        &self,
        path: &TranscriptFilePath,
        harness: AgentHarness,
        offset: u64,
    ) -> anyhow::Result<TranscriptLinesRead>;

    async fn read_session_index(
        &self,
        path: &TranscriptFilePath,
        offset: u64,
    ) -> anyhow::Result<TranscriptSessionIndexRead>;

    /// The meta file's description and type, or none when it is missing or unreadable.
    async fn read_subagent_meta(
        &self,
        path: &TranscriptFilePath,
    ) -> anyhow::Result<Option<ClaudeSubagentMeta>>;
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "test setup and assertions")]
mod tests {
    use mimux_models::agents::ClaudeHome;

    use super::*;

    fn account(name: &str, home: &str, harness: AgentHarness) -> ClaudeAccount {
        ClaudeAccount {
            name: ClaudeAccountName::try_new(name.to_owned()).unwrap(),
            home: ClaudeHome::try_new(home.to_owned()).unwrap(),
            harness,
        }
    }

    fn discovered(harness: AgentHarness, path: &str, suffix: &str) -> DiscoveredTranscriptHome {
        DiscoveredTranscriptHome {
            harness,
            path: PathBuf::from(path),
            suffix: suffix.to_owned(),
        }
    }

    fn names(homes: &[TranscriptHome]) -> Vec<(AgentHarness, String, String)> {
        homes
            .iter()
            .map(|home| {
                (
                    home.account.harness,
                    home.account.name.to_string(),
                    home.path.display().to_string(),
                )
            })
            .collect()
    }

    #[test]
    fn configured_accounts_keep_their_names_and_other_homes_take_defaults_or_suffixes() {
        let sources = TranscriptHomeSources {
            configured: vec![
                account("main", "/home/ana/.claude", AgentHarness::ClaudeCode),
                account("alt", "/home/ana/.claude-alt", AgentHarness::ClaudeCode),
            ],
            claude_default: Some(PathBuf::from("/home/ana/.claude")),
            codex_default: Some(PathBuf::from("/home/ana/.codex")),
            home_directory: PathBuf::from("/home/ana"),
        };
        let homes = resolve_transcript_homes(
            &sources,
            vec![
                discovered(AgentHarness::ClaudeCode, "/home/ana/.claude-alt", "alt"),
                discovered(AgentHarness::ClaudeCode, "/home/ana/.claude-wrk", "wrk"),
                discovered(AgentHarness::Codex, "/home/ana/.codex-alt", "alt"),
                discovered(AgentHarness::Codex, "/home/ana/.codex-x", "!bad"),
            ],
        );
        let claude = AgentHarness::ClaudeCode;
        let codex = AgentHarness::Codex;
        assert_eq!(
            names(&homes),
            [
                (claude, "main".into(), "/home/ana/.claude".into()),
                (claude, "alt".into(), "/home/ana/.claude-alt".into()),
                (codex, "main".into(), "/home/ana/.codex".into()),
                (claude, "wrk".into(), "/home/ana/.claude-wrk".into()),
                (codex, "alt".into(), "/home/ana/.codex-alt".into()),
            ]
        );
    }

    #[test]
    fn a_default_home_whose_name_is_taken_goes_by_default_and_a_taken_suffix_is_left_out() {
        let sources = TranscriptHomeSources {
            configured: vec![account("main", "/srv/claude", AgentHarness::ClaudeCode)],
            claude_default: Some(PathBuf::from("/home/ana/.claude")),
            codex_default: None,
            home_directory: PathBuf::from("/home/ana"),
        };
        let homes = resolve_transcript_homes(
            &sources,
            vec![discovered(
                AgentHarness::ClaudeCode,
                "/home/ana/.claude-main",
                "main",
            )],
        );
        assert_eq!(
            names(&homes),
            [
                (
                    AgentHarness::ClaudeCode,
                    "main".into(),
                    "/srv/claude".into()
                ),
                (
                    AgentHarness::ClaudeCode,
                    "default".into(),
                    "/home/ana/.claude".into()
                ),
            ]
        );
    }
}
