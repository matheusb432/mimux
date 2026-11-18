//! Variables that mark the session of the process that set them, such as a multiplexer's pane or
//! a coding agent's command, which a program started for another session must not inherit.

use std::ffi::OsStr;

/// Names the variables a multiplexer exports to identify its own panes.
pub const NESTED_MULTIPLEXER_VARIABLES: [&str; 4] =
    ["TMUX", "TMUX_PANE", "HC_TERMINAL_ID", "HC_TERMINAL_SOCKET"];

/// Names the variables a coding agent exports to the commands it runs, which identify its own
/// session.
pub const AGENT_SESSION_VARIABLES: [&str; 18] = [
    "AI_AGENT",
    "CLAUDECODE",
    "CLAUDE_CODE_CHILD_SESSION",
    "CLAUDE_CODE_ENABLE_PROMPT_SUGGESTION",
    "CLAUDE_CODE_ENTRYPOINT",
    "CLAUDE_CODE_EXECPATH",
    "CLAUDE_CODE_MESSAGING_SOCKET",
    "CLAUDE_CODE_MESSAGING_TOKEN",
    "CLAUDE_CODE_SESSION_ATTENDED",
    "CLAUDE_CODE_SESSION_ID",
    "CLAUDE_CODE_SHELL",
    "CLAUDE_CODE_SHELL_PREFIX",
    "CLAUDE_EFFORT",
    "CLAUDE_PID",
    "CODEX_SANDBOX",
    "CODEX_SANDBOX_NETWORK_DISABLED",
    "CODEX_THREAD_ID",
    "PWF_SESSION",
];

/// Whether `name` marks the session of the process that set it: a multiplexer pane or a coding
/// agent's command.
#[must_use]
pub fn names_caller_session(name: &OsStr) -> bool {
    NESTED_MULTIPLEXER_VARIABLES
        .iter()
        .chain(&AGENT_SESSION_VARIABLES)
        .any(|caller| name == *caller)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn multiplexer_and_agent_markers_name_a_caller_session_and_their_lookalikes_do_not() {
        for marker in ["TMUX", "HC_TERMINAL_SOCKET", "CLAUDECODE", "PWF_SESSION"] {
            assert!(names_caller_session(OsStr::new(marker)), "{marker}");
        }
        for other in ["TMUX_TMPDIR", "CLAUDE_CODE_PLUGIN_DIRS", "PATH", "tmux"] {
            assert!(!names_caller_session(OsStr::new(other)), "{other}");
        }
    }
}
