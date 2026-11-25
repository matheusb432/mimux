//! The agent that started this process, located by the tmux pane or herdr-core terminal it
//! inherited.

use std::fmt;

use mimux_models::{SessionName, agents::AgentStatuses, terminal_activity::TerminalPaneId};
use mimux_wire::agents::session_environment::{AgentReportPanes, PaneVariables};

use crate::panes::{ListedServer, PaneListing};

/// Where the calling agent runs: its tmux pane, from `TMUX` and `TMUX_PANE`, and its herdr-core
/// terminal, from `HC_TERMINAL_SOCKET` and `HC_TERMINAL_ID`.
pub(crate) struct Caller {
    panes: AgentReportPanes,
}

/// The pane the caller runs in, as it shows to the caller.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum CallerPane {
    Tmux(TerminalPaneId),
    HerdrCore(TerminalPaneId),
}

impl CallerPane {
    pub(crate) const fn id(self) -> TerminalPaneId {
        match self {
            Self::Tmux(pane) | Self::HerdrCore(pane) => pane,
        }
    }
}

impl fmt::Display for CallerPane {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Tmux(pane) => write!(formatter, "pane %{}", pane.get()),
            Self::HerdrCore(terminal) => match terminal.herdr_core_address() {
                Some(address) => write!(formatter, "terminal {address}"),
                None => write!(formatter, "terminal {}", terminal.get()),
            },
        }
    }
}

impl Caller {
    pub(crate) fn from_environment() -> Self {
        let variable = |name| std::env::var(name).ok();
        let (tmux, tmux_pane, hc_terminal_socket, hc_terminal_id) = (
            variable("TMUX"),
            variable("TMUX_PANE"),
            variable("HC_TERMINAL_SOCKET"),
            variable("HC_TERMINAL_ID"),
        );
        Self {
            panes: AgentReportPanes::from_variables(PaneVariables {
                tmux: tmux.as_deref(),
                tmux_pane: tmux_pane.as_deref(),
                hc_terminal_socket: hc_terminal_socket.as_deref(),
                hc_terminal_id: hc_terminal_id.as_deref(),
            }),
        }
    }

    /// The caller's pane. With both, the tmux pane: Mimux starts herdr-core terminals without
    /// tmux's variables, so both mean a tmux server started inside a herdr-core terminal.
    pub(crate) fn pane(&self) -> Option<CallerPane> {
        match (&self.panes.tmux, &self.panes.herdr_core) {
            (Some(tmux), _) => Some(CallerPane::Tmux(tmux.pane)),
            (None, Some(terminal)) => Some(CallerPane::HerdrCore(terminal.pane)),
            (None, None) => None,
        }
    }

    /// The caller's pane on the server `panes` lists: the one of its own socket, or the caller's
    /// pane when the listing names no server, as a Mimux that lists none or predates the socket.
    pub(crate) fn pane_on(&self, panes: &PaneListing) -> Option<TerminalPaneId> {
        match &panes.server {
            Some(ListedServer::Tmux(socket)) => self.panes.tmux_pane_at(socket.as_ref()),
            Some(ListedServer::HerdrCore(socket)) => {
                self.panes.herdr_core_terminal_at(socket.as_ref())
            }
            None => self.pane().map(CallerPane::id),
        }
    }

    /// The caller's session: the one the agent this machine reports in the caller's pane names,
    /// else the one of this machine's sessions that holds the caller's pane, of the server the
    /// listing names.
    pub(crate) fn session<'a>(
        &self,
        agents: &'a AgentStatuses,
        panes: &'a PaneListing,
    ) -> Option<&'a SessionName> {
        let pane = self.pane_on(panes)?;
        let reported = agents
            .as_slice()
            .iter()
            .find(|agent| agent.pane == pane)
            .map(|agent| &agent.session);
        reported.or_else(|| {
            panes
                .sessions
                .iter()
                .find(|session| session.panes.iter().any(|listed| listed.id == pane))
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
    const CORE: &str = "/run/user/1000/herdr-core/default.sock";

    fn in_tmux(pane: u32) -> Caller {
        Caller {
            panes: AgentReportPanes::tmux(SOCKET, TerminalPaneId::new(pane)),
        }
    }

    fn in_herdr_core(terminal: u32) -> Caller {
        Caller {
            panes: AgentReportPanes::herdr_core(CORE, TerminalPaneId::new(terminal)),
        }
    }

    fn listing(server: Option<ListedServer>) -> PaneListing {
        PaneListing {
            sessions: vec![
                session_panes("listed", &[3]),
                session_panes("other", &[4, 5]),
            ],
            server,
        }
    }

    #[test]
    fn the_callers_session_is_its_agents_else_the_one_holding_its_pane() {
        let agents = AgentStatuses::try_new(vec![fixtures::agent(
            "c-1",
            "reported",
            3,
            AgentActivity::Working,
        )])
        .unwrap();
        let session = |caller: Caller, panes: &PaneListing| {
            caller.session(&agents, panes).map(ToString::to_string)
        };
        let own = listing(Some(ListedServer::Tmux(SOCKET.to_owned())));

        assert_eq!(session(in_tmux(3), &own).as_deref(), Some("reported"));
        assert_eq!(session(in_tmux(5), &own).as_deref(), Some("other"));
        assert_eq!(
            session(in_tmux(5), &listing(None)).as_deref(),
            Some("other")
        );
        assert_eq!(session(in_tmux(9), &own), None);
        let outside = Caller {
            panes: AgentReportPanes::default(),
        };
        assert_eq!(session(outside, &own), None);

        let another_server = listing(Some(ListedServer::Tmux("/tmp/tmux-1000/work".to_owned())));
        assert_eq!(session(in_tmux(5), &another_server), None);
        assert_eq!(session(in_tmux(3), &another_server), None);
    }

    #[test]
    fn a_caller_in_a_herdr_core_terminal_finds_its_session_on_that_core() {
        let agents = AgentStatuses::try_new(Vec::new()).unwrap();
        let core = listing(Some(ListedServer::HerdrCore(CORE.to_owned())));
        let tmux = listing(Some(ListedServer::Tmux(SOCKET.to_owned())));

        assert_eq!(
            in_herdr_core(4)
                .session(&agents, &core)
                .map(ToString::to_string)
                .as_deref(),
            Some("other")
        );
        assert_eq!(in_herdr_core(4).session(&agents, &tmux), None);
        assert_eq!(in_tmux(4).session(&agents, &core), None);
        assert_eq!(
            in_herdr_core(20)
                .pane()
                .map(|pane| pane.to_string())
                .as_deref(),
            Some("terminal t1b")
        );
        assert_eq!(
            in_tmux(3).pane().map(|pane| pane.to_string()).as_deref(),
            Some("pane %3")
        );
    }
}
