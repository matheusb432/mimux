//! Reads the environment that tmux, pwf, and Claude Code give an agent's hooks.

use mimux_models::{
    agents::{AGENT_TASKS_MAX, AgentTaskId, AgentTaskIds, ClaudeHome},
    terminal_activity::TerminalPaneId,
};

/// The home of `CLAUDE_CONFIG_DIR`; only an absolute one names a home other than the default.
#[must_use]
pub fn claude_home(config_directory: &str) -> Option<ClaudeHome> {
    ClaudeHome::try_new(config_directory.trim_end_matches('/').to_owned()).ok()
}

/// The server socket of `TMUX`, which tmux sets to `<socket>,<server pid>,<session index>`.
#[must_use]
pub fn tmux_socket_path(tmux: &str) -> Option<&str> {
    let mut fields = tmux.rsplitn(3, ',');
    let (_, _, socket) = (fields.next()?, fields.next()?, fields.next()?);
    (!socket.is_empty()).then_some(socket)
}

/// The pane of `TMUX_PANE`, such as `%12`.
#[must_use]
pub fn tmux_pane(pane: &str) -> Option<TerminalPaneId> {
    let digits = pane.strip_prefix('%')?;
    if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    digits.parse().ok().map(TerminalPaneId::new)
}

/// The tasks of `PWF_SESSION`, which pwf sets to `<session>:<agent>:<TASK>[,<TASK>]` for a
/// dispatched session. Invalid and repeated IDs are skipped, and at most the bound is kept.
#[must_use]
pub fn pwf_session_tasks(session: &str) -> AgentTaskIds {
    let Some(tasks) = session.splitn(3, ':').nth(2) else {
        return AgentTaskIds::default();
    };
    let mut ids = Vec::new();
    for id in tasks
        .split(',')
        .filter_map(|id| AgentTaskId::try_new(id.trim().to_owned()).ok())
    {
        if ids.len() == AGENT_TASKS_MAX {
            break;
        }
        if !ids.contains(&id) {
            ids.push(id);
        }
    }
    AgentTaskIds::try_new(ids).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tmux_variables_name_the_socket_and_pane() {
        assert_eq!(
            tmux_socket_path("/tmp/tmux-1000/default,7212,19"),
            Some("/tmp/tmux-1000/default")
        );
        assert_eq!(
            tmux_socket_path("/tmp/odd,name/default,1,0"),
            Some("/tmp/odd,name/default")
        );
        assert_eq!(tmux_socket_path("/tmp/tmux-1000/default"), None);
        assert_eq!(tmux_pane("%25"), Some(TerminalPaneId::new(25)));
        for invalid in ["25", "%", "%-1", "%2x"] {
            assert_eq!(tmux_pane(invalid), None);
        }
    }

    #[test]
    fn claude_homes_are_absolute_config_directories() {
        assert_eq!(
            claude_home("/home/ana/.claude-work/").map(|home| home.to_string()),
            Some("/home/ana/.claude-work".to_owned())
        );
        for other in ["", "~/.claude-work", ".claude", "/"] {
            assert_eq!(claude_home(other), None);
        }
    }

    #[test]
    fn pwf_sessions_name_their_dispatched_tasks() {
        let ids = |session| {
            pwf_session_tasks(session)
                .as_slice()
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            ids("8f05db5d:claude:MUX-0290,MUX-0291,MUX-0290, bad id"),
            ["MUX-0290", "MUX-0291"]
        );
        assert_eq!(ids("8f05db5d:claude"), Vec::<String>::new());
        let many = (0..20)
            .map(|index| format!("T-{index}"))
            .collect::<Vec<_>>();
        assert_eq!(
            pwf_session_tasks(&format!("s:claude:{}", many.join(",")))
                .as_slice()
                .len(),
            AGENT_TASKS_MAX
        );
    }
}
