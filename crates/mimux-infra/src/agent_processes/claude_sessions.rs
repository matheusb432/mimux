//! Claude Code's session files: each running session writes `<home>/sessions/<pid>.json` with
//! its conversation, process, tmux pane, working directory, and status.

use std::{collections::HashSet, io::Read as _, path::Path};

use mimux_models::{
    agents::{
        AgentConversationId, AgentTime, AgentWorkingDirectory, ClaudeHome, ClaudeSessionStatus,
    },
    terminal_activity::TerminalPaneId,
};
use serde_json::Value;

use super::AgentProcess;

const SESSIONS_DIRECTORY_NAME: &str = "sessions";
const SESSION_FILE_EXTENSION: &str = "json";
/// Bounds the entries one sessions directory lists, which also holds other files.
const SESSION_DIRECTORY_ENTRIES_MAX: usize = 1024;
/// Bounds the session files read from one home, far above the sessions one machine runs.
const SESSION_FILES_READ_MAX: usize = 256;
/// Bounds one session file, which holds a few hundred bytes.
const SESSION_FILE_BYTES_MAX: u64 = 64 * 1024;

/// A Claude Code session file, as far as it decodes.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ClaudeSessionFile {
    pub conversation: AgentConversationId,
    pub process: AgentProcess,
    pub status: ClaudeSessionStatus,
    /// When the status last changed, else when the file did.
    pub status_changed_at: Option<AgentTime>,
    /// The pane of its `tmux`, which names `<session>:@<window>.%<pane>`.
    pub pane: Option<TerminalPaneId>,
    pub working_directory: Option<AgentWorkingDirectory>,
}

/// The session files of `homes`, each sessions directory read once however many homes reach it.
/// Files that cannot be read or decoded, and the directory's other files, are skipped.
pub fn read_claude_sessions<'a>(
    homes: impl IntoIterator<Item = &'a ClaudeHome>,
) -> Vec<ClaudeSessionFile> {
    let mut listed = HashSet::new();
    let mut sessions = Vec::new();
    for home in homes {
        let Ok(directory) = Path::new(home.as_ref())
            .join(SESSIONS_DIRECTORY_NAME)
            .canonicalize()
        else {
            continue;
        };
        if !listed.insert(directory.clone()) {
            continue;
        }
        let Ok(entries) = std::fs::read_dir(&directory) else {
            continue;
        };
        sessions.extend(
            entries
                .take(SESSION_DIRECTORY_ENTRIES_MAX)
                .filter_map(Result::ok)
                // Reading anything else, such as a pipe, could wait forever.
                .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_file()))
                .map(|entry| entry.path())
                .filter(|path| {
                    path.extension()
                        .is_some_and(|extension| extension == SESSION_FILE_EXTENSION)
                })
                .take(SESSION_FILES_READ_MAX)
                .filter_map(|path| read_bounded(&path))
                .filter_map(|bytes| decode(&bytes)),
        );
    }
    sessions
}

/// The file's bytes, or `None` when it cannot be read or exceeds its bound.
fn read_bounded(path: &Path) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .ok()?
        .take(SESSION_FILE_BYTES_MAX + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    u64::try_from(bytes.len())
        .is_ok_and(|length| length <= SESSION_FILE_BYTES_MAX)
        .then_some(bytes)
}

/// A session file needs its conversation and process; any other field that is missing or does
/// not read as expected stays unknown.
fn decode(bytes: &[u8]) -> Option<ClaudeSessionFile> {
    let record: serde_json::Map<String, Value> = serde_json::from_slice(bytes).ok()?;
    let text = |name: &str| record.get(name).and_then(Value::as_str);
    let number = |name: &str| {
        record
            .get(name)
            .and_then(|value| value.as_u64().or_else(|| value.as_str()?.parse().ok()))
    };
    let conversation = AgentConversationId::try_new(text("sessionId")?.to_owned()).ok()?;
    let pid = number("pid")
        .and_then(|pid| u32::try_from(pid).ok())
        .filter(|pid| *pid > 0)?;
    let status = match text("status") {
        Some("busy") => ClaudeSessionStatus::Busy,
        Some("idle") => ClaudeSessionStatus::Idle,
        _ => ClaudeSessionStatus::Other,
    };
    let status_changed_at = number("statusUpdatedAt")
        .or_else(|| number("updatedAt"))
        .and_then(|millis| i64::try_from(millis).ok())
        .map(|millis| AgentTime::from_unix_micros(millis.saturating_mul(1000)));
    Some(ClaudeSessionFile {
        conversation,
        process: AgentProcess {
            pid,
            start_ticks: number("procStart"),
        },
        status,
        status_changed_at,
        pane: text("tmux").and_then(tmux_pane),
        working_directory: text("cwd")
            .and_then(|cwd| AgentWorkingDirectory::try_new(cwd.to_owned()).ok()),
    })
}

/// The pane of `<session>:@<window>.%<pane>`; tmux keeps `.` out of session names.
fn tmux_pane(tmux: &str) -> Option<TerminalPaneId> {
    let (_, digits) = tmux.rsplit_once(".%")?;
    if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    digits.parse().ok().map(TerminalPaneId::new)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "test setup and assertions")]
mod tests {
    use super::*;

    const BUSY: &str = r#"{"pid":4242,"sessionId":"conversation-busy","cwd":"/work/orchard",
        "startedAt":1700000000000,"procStart":"98765","kind":"interactive",
        "tmux":"orchard:@2.%17","name":"Plan the raised bed","status":"busy",
        "statusUpdatedAt":1700000005000,"updatedAt":1700000009000,"futureField":{"nested":[1]}}"#;

    fn home(root: &Path, name: &str) -> ClaudeHome {
        let home = root.join(name);
        std::fs::create_dir_all(home.join(SESSIONS_DIRECTORY_NAME)).unwrap();
        ClaudeHome::try_new(home.to_str().unwrap().to_owned()).unwrap()
    }

    fn write(home: &ClaudeHome, name: &str, contents: &str) {
        std::fs::write(
            Path::new(home.as_ref())
                .join(SESSIONS_DIRECTORY_NAME)
                .join(name),
            contents,
        )
        .unwrap();
    }

    fn conversations(sessions: &[ClaudeSessionFile]) -> Vec<String> {
        let mut conversations: Vec<_> = sessions
            .iter()
            .map(|session| session.conversation.to_string())
            .collect();
        conversations.sort();
        conversations
    }

    #[test]
    fn a_session_file_names_its_conversation_process_pane_and_status() {
        let root = tempfile::tempdir().unwrap();
        let main = home(root.path(), ".claude");
        write(&main, "4242.json", BUSY);
        assert_eq!(
            read_claude_sessions([&main]),
            [ClaudeSessionFile {
                conversation: AgentConversationId::try_new("conversation-busy".to_owned()).unwrap(),
                process: AgentProcess {
                    pid: 4242,
                    start_ticks: Some(98_765),
                },
                status: ClaudeSessionStatus::Busy,
                status_changed_at: Some(AgentTime::from_unix_micros(1_700_000_005_000_000)),
                pane: Some(TerminalPaneId::new(17)),
                working_directory: AgentWorkingDirectory::try_new("/work/orchard".to_owned()).ok(),
            }]
        );
    }

    #[test]
    fn files_that_do_not_decode_or_are_not_sessions_are_skipped_and_optional_fields_stay_unknown() {
        let root = tempfile::tempdir().unwrap();
        let main = home(root.path(), ".claude");
        write(&main, "1.json", "{not json");
        write(&main, "2.json", r#"{"pid":2,"status":"busy"}"#);
        write(
            &main,
            "3.json",
            r#"{"sessionId":"no-process","status":"idle"}"#,
        );
        write(&main, "4.json", r#"{"sessionId":"bad id!","pid":4}"#);
        write(&main, "5.json", r#"["sessionId","pid"]"#);
        write(&main, "6.abc123.key", r#"{"sessionId":"a-key","pid":6}"#);
        write(
            &main,
            "7.json",
            r#"{"sessionId":"sparse","pid":"7","status":"shell","tmux":"orchard","cwd":"relative","procStart":true}"#,
        );
        write(
            &main,
            "8.json",
            &format!(
                r#"{{"sessionId":"huge","pid":8,"pad":"{}"}}"#,
                "x".repeat(70_000)
            ),
        );
        let sessions = read_claude_sessions([&main]);
        assert_eq!(conversations(&sessions), ["sparse"]);
        assert_eq!(
            sessions[0],
            ClaudeSessionFile {
                conversation: AgentConversationId::try_new("sparse".to_owned()).unwrap(),
                process: AgentProcess {
                    pid: 7,
                    start_ticks: None,
                },
                status: ClaudeSessionStatus::Other,
                status_changed_at: None,
                pane: None,
                working_directory: None,
            }
        );
    }

    #[cfg(unix)]
    #[test]
    fn homes_that_share_a_sessions_directory_list_it_once_and_missing_homes_list_nothing() {
        let root = tempfile::tempdir().unwrap();
        let main = home(root.path(), ".claude");
        write(&main, "4242.json", BUSY);
        let alternate = root.path().join(".claude-alt");
        std::fs::create_dir(&alternate).unwrap();
        std::os::unix::fs::symlink(
            Path::new(main.as_ref()).join(SESSIONS_DIRECTORY_NAME),
            alternate.join(SESSIONS_DIRECTORY_NAME),
        )
        .unwrap();
        let alternate = ClaudeHome::try_new(alternate.to_str().unwrap().to_owned()).unwrap();
        let missing = ClaudeHome::try_new(
            root.path()
                .join(".claude-missing")
                .to_str()
                .unwrap()
                .to_owned(),
        )
        .unwrap();
        let work = home(root.path(), ".claude-work");
        write(
            &work,
            "77.json",
            r#"{"sessionId":"conversation-work","pid":77}"#,
        );

        let sessions = read_claude_sessions([&main, &alternate, &missing, &work]);
        assert_eq!(
            conversations(&sessions),
            ["conversation-busy", "conversation-work"]
        );
    }
}
