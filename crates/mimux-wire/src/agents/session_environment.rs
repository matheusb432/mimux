//! Reads the environment that tmux, herdr-core, pwf, and Claude Code give an agent's hooks.

use std::path::Path;

use mimux_models::{
    agents::{AGENT_TASKS_MAX, AgentTaskId, AgentTaskIds, ClaudeHome},
    terminal_activity::TerminalPaneId,
};

/// A pane and the socket of the multiplexer server that runs it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MultiplexerPane {
    pub server_socket: String,
    pub pane: TerminalPaneId,
}

impl MultiplexerPane {
    fn on_server(&self, socket: &Path) -> Option<TerminalPaneId> {
        (Path::new(&self.server_socket) == socket).then_some(self.pane)
    }
}

/// The multiplexer panes an agent's environment names, at most one per multiplexer, which the
/// server resolves to the pane of the one it drives.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct AgentReportPanes {
    /// `TMUX`'s server socket and `TMUX_PANE`.
    pub tmux: Option<MultiplexerPane>,
    /// `HC_TERMINAL_SOCKET` and the terminal `HC_TERMINAL_ID` addresses.
    pub herdr_core: Option<MultiplexerPane>,
}

/// The variables that place a process in a multiplexer's pane, as its environment holds them.
#[derive(Clone, Copy, Debug, Default)]
pub struct PaneVariables<'a> {
    pub tmux: Option<&'a str>,
    pub tmux_pane: Option<&'a str>,
    pub hc_terminal_socket: Option<&'a str>,
    pub hc_terminal_id: Option<&'a str>,
}

impl AgentReportPanes {
    /// The panes `variables` name; a multiplexer whose pair is incomplete or malformed names
    /// none.
    #[must_use]
    pub fn from_variables(variables: PaneVariables<'_>) -> Self {
        let tmux = variables
            .tmux
            .and_then(tmux_socket_path)
            .zip(variables.tmux_pane.and_then(tmux_pane))
            .map(|(socket, pane)| MultiplexerPane {
                server_socket: socket.to_owned(),
                pane,
            });
        let herdr_core = variables
            .hc_terminal_socket
            .filter(|socket| !socket.is_empty())
            .zip(
                variables
                    .hc_terminal_id
                    .and_then(TerminalPaneId::from_herdr_core_address),
            )
            .map(|(socket, pane)| MultiplexerPane {
                server_socket: socket.to_owned(),
                pane,
            });
        Self { tmux, herdr_core }
    }

    /// Only the tmux pane `pane` of the server listening at `server_socket`.
    #[must_use]
    pub fn tmux(server_socket: impl Into<String>, pane: TerminalPaneId) -> Self {
        Self {
            tmux: Some(MultiplexerPane {
                server_socket: server_socket.into(),
                pane,
            }),
            herdr_core: None,
        }
    }

    /// Only the terminal `terminal` of the herdr-core core listening at `server_socket`.
    #[must_use]
    pub fn herdr_core(server_socket: impl Into<String>, terminal: TerminalPaneId) -> Self {
        Self {
            tmux: None,
            herdr_core: Some(MultiplexerPane {
                server_socket: server_socket.into(),
                pane: terminal,
            }),
        }
    }

    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.tmux.is_none() && self.herdr_core.is_none()
    }

    /// The pane on the tmux server listening at `socket`, if the agent runs there.
    #[must_use]
    pub fn tmux_pane_at(&self, socket: &Path) -> Option<TerminalPaneId> {
        self.tmux.as_ref()?.on_server(socket)
    }

    /// The terminal of the herdr-core core listening at `socket`, if the agent runs there.
    #[must_use]
    pub fn herdr_core_terminal_at(&self, socket: &Path) -> Option<TerminalPaneId> {
        self.herdr_core.as_ref()?.on_server(socket)
    }
}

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
    fn panes_come_from_complete_tmux_and_herdr_core_pairs() {
        let both = AgentReportPanes::from_variables(PaneVariables {
            tmux: Some("/tmp/tmux-1000/default,7212,19"),
            tmux_pane: Some("%25"),
            hc_terminal_socket: Some("/run/user/1000/herdr-core/default.sock"),
            hc_terminal_id: Some("t1b"),
        });
        let tmux = Path::new("/tmp/tmux-1000/default");
        let core = Path::new("/run/user/1000/herdr-core/default.sock");
        assert_eq!(both.tmux_pane_at(tmux), Some(TerminalPaneId::new(25)));
        assert_eq!(
            both.herdr_core_terminal_at(core),
            Some(TerminalPaneId::new(20))
        );
        assert_eq!(both.tmux_pane_at(core), None);
        assert_eq!(
            both.herdr_core_terminal_at(Path::new("/tmp/other.sock")),
            None
        );

        let partial = AgentReportPanes::from_variables(PaneVariables {
            tmux: Some("/tmp/tmux-1000/default,7212,19"),
            hc_terminal_socket: Some(""),
            hc_terminal_id: Some("t7"),
            ..PaneVariables::default()
        });
        assert!(partial.is_empty());
        let malformed = AgentReportPanes::from_variables(PaneVariables {
            hc_terminal_socket: Some("/run/user/1000/herdr-core/default.sock"),
            hc_terminal_id: Some("work"),
            ..PaneVariables::default()
        });
        assert!(malformed.is_empty());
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
