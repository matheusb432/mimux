//! The agent that started this process, located by the tmux pane it inherited.

use std::path::Path;

use mimux_models::{SessionName, agents::AgentStatuses, terminal_activity::TerminalPaneId};
use mimux_wire::agents::session_environment;

use crate::panes::PaneListing;

/// Where the calling agent runs: its tmux pane, from `TMUX_PANE`, when `TMUX` places it in
/// tmux.
pub(crate) struct Caller {
    /// The pane and the socket of the tmux server that runs it.
    pane: Option<(TerminalPaneId, String)>,
}

impl Caller {
    pub(crate) fn from_environment() -> Self {
        let socket = std::env::var("TMUX")
            .ok()
            .and_then(|tmux| session_environment::tmux_socket_path(&tmux).map(str::to_owned));
        let pane = std::env::var("TMUX_PANE")
            .ok()
            .and_then(|pane| session_environment::tmux_pane(&pane));
        Self {
            pane: pane.zip(socket),
        }
    }

    pub(crate) fn pane(&self) -> Option<TerminalPaneId> {
        self.pane.as_ref().map(|(pane, _)| *pane)
    }

    /// The caller's session: the one the agent this machine reports in the caller's pane names,
    /// whose report the server checked came from its own tmux, else the one of this machine's
    /// sessions that holds the caller's pane, unless the listing names another tmux server than
    /// the caller's.
    pub(crate) fn session<'a>(
        &self,
        agents: &'a AgentStatuses,
        panes: &'a PaneListing,
    ) -> Option<&'a SessionName> {
        let (pane, socket) = self.pane.as_ref()?;
        let reported = agents
            .as_slice()
            .iter()
            .find(|agent| agent.pane == *pane)
            .map(|agent| &agent.session);
        let same_server = panes
            .tmux_socket
            .as_deref()
            .is_none_or(|listed| Path::new(listed) == Path::new(socket));
        reported.or_else(|| {
            panes
                .sessions
                .iter()
                .filter(|_| same_server)
                .find(|session| session.panes.iter().any(|listed| listed.id == *pane))
                .map(|session| &session.session)
        })
    }
}

#[cfg(test)]
mod tests {
    use mimux_models::agents::AgentActivity;

    use super::*;
    use crate::{
        fixtures,
        panes::{Pane, SessionPanes},
    };

    fn session_panes(session: &str, panes: &[u32]) -> SessionPanes {
        SessionPanes {
            session: SessionName::try_new(session.to_owned()).unwrap(),
            attached_clients: 0,
            panes: panes
                .iter()
                .map(|id| Pane {
                    id: TerminalPaneId::new(*id),
                    active: false,
                    command: "zsh".to_owned(),
                    directory: None,
                })
                .collect(),
        }
    }

    const SOCKET: &str = "/tmp/tmux-1000/default";

    #[test]
    fn the_callers_session_is_its_agents_else_the_one_holding_its_pane() {
        let caller = |pane| Caller {
            pane: Some((TerminalPaneId::new(pane), SOCKET.to_owned())),
        };
        let agents = AgentStatuses::try_new(vec![fixtures::agent(
            "c-1",
            "reported",
            3,
            AgentActivity::Working,
        )])
        .unwrap();
        let listing = |tmux_socket: Option<&str>| PaneListing {
            sessions: vec![
                session_panes("listed", &[3]),
                session_panes("other", &[4, 5]),
            ],
            tmux_socket: tmux_socket.map(str::to_owned),
        };
        let session = |caller: Caller, panes: &PaneListing| {
            caller.session(&agents, panes).map(ToString::to_string)
        };
        let own = listing(Some(SOCKET));

        assert_eq!(session(caller(3), &own).as_deref(), Some("reported"));
        assert_eq!(session(caller(5), &own).as_deref(), Some("other"));
        assert_eq!(session(caller(5), &listing(None)).as_deref(), Some("other"));
        assert_eq!(session(caller(9), &own), None);
        assert_eq!(session(Caller { pane: None }, &own), None);

        let another_server = listing(Some("/tmp/tmux-1000/work"));
        assert_eq!(session(caller(5), &another_server), None);
        assert_eq!(
            session(caller(3), &another_server).as_deref(),
            Some("reported")
        );
    }
}
