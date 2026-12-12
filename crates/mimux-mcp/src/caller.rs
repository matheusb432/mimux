//! The agent that calls a tool: the Codex thread a request names, located through the agent this
//! machine tracks for it, else the tmux pane or herdr-core terminal this process inherited.
//!
//! Interactive Codex runs MCP servers from its shared app-server daemon, whose environment is
//! that of the terminal that first started it, and one server process can serve several of its
//! threads, so a Codex caller's own pane comes from the thread its request names.

use std::fmt;

use mimux_models::{
    SessionName,
    agents::{AgentConversationId, AgentHarness, AgentStatus, AgentStatuses},
    terminal_activity::TerminalPaneId,
};
use mimux_wire::agents::session_environment::{AgentReportPanes, PaneVariables};
use rmcp::model::RequestMetaObject;

use crate::panes::{ListedServer, PaneListing};

/// The `_meta` keys Codex sets on each tool call: the calling thread, then the session of the
/// thread that spawned it, which is that thread itself for a main thread.
const CODEX_META_KEYS: [&str; 2] = ["threadId", "sessionId"];

/// The panes this process inherited: its tmux pane, from `TMUX` and `TMUX_PANE`, and its
/// herdr-core terminal, from `HC_TERMINAL_SOCKET` and `HC_TERMINAL_ID`.
pub(crate) struct CallerEnvironment {
    panes: AgentReportPanes,
}

impl CallerEnvironment {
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

    /// The caller of the request `meta` belongs to.
    pub(crate) fn caller(&self, meta: &RequestMetaObject) -> Caller<'_> {
        let codex_conversations = CODEX_META_KEYS
            .iter()
            .filter_map(|key| meta.get(*key)?.as_str())
            .filter_map(|value| AgentConversationId::try_new(value.to_owned()).ok())
            .collect();
        Caller {
            panes: &self.panes,
            codex_conversations,
        }
    }
}

/// Where one request's caller runs.
pub(crate) struct Caller<'a> {
    panes: &'a AgentReportPanes,
    /// The Codex conversations the request names, the calling thread's first.
    codex_conversations: Vec<AgentConversationId>,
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

impl Caller<'_> {
    /// Whether locating the caller needs this machine's agents and panes.
    pub(crate) fn is_locatable(&self) -> bool {
        !self.codex_conversations.is_empty() || self.environment_pane().is_some()
    }

    /// The pane this process inherited. With both, the tmux pane: Mimux starts herdr-core
    /// terminals without tmux's variables, so both mean a tmux server started inside a herdr-core
    /// terminal.
    pub(crate) fn environment_pane(&self) -> Option<CallerPane> {
        match (&self.panes.tmux, &self.panes.herdr_core) {
            (Some(tmux), _) => Some(CallerPane::Tmux(tmux.pane)),
            (None, Some(terminal)) => Some(CallerPane::HerdrCore(terminal.pane)),
            (None, None) => None,
        }
    }

    /// The caller's pane as it shows: the pane of the Codex agent this machine tracks for the
    /// request's thread, else the inherited one.
    pub(crate) fn pane(&self, agents: &AgentStatuses, panes: &PaneListing) -> Option<CallerPane> {
        let Some(agent) = self.codex_agent(agents) else {
            return self.environment_pane();
        };
        let herdr_core = match &panes.server {
            Some(ListedServer::HerdrCore(_)) => true,
            Some(ListedServer::Tmux(_)) => false,
            None => matches!(self.environment_pane(), Some(CallerPane::HerdrCore(_))),
        };
        Some(if herdr_core {
            CallerPane::HerdrCore(agent.pane)
        } else {
            CallerPane::Tmux(agent.pane)
        })
    }

    /// The caller's pane on the server `panes` lists: the Codex agent's for the request's
    /// thread, else the inherited one of that server's socket, or the inherited pane when the
    /// listing names no server, as a Mimux that lists none or predates the socket.
    pub(crate) fn pane_on(
        &self,
        agents: &AgentStatuses,
        panes: &PaneListing,
    ) -> Option<TerminalPaneId> {
        if let Some(agent) = self.codex_agent(agents) {
            return Some(agent.pane);
        }
        match &panes.server {
            Some(ListedServer::Tmux(socket)) => self.panes.tmux_pane_at(socket.as_ref()),
            Some(ListedServer::HerdrCore(socket)) => {
                self.panes.herdr_core_terminal_at(socket.as_ref())
            }
            None => self.environment_pane().map(CallerPane::id),
        }
    }

    /// The caller's session: the one of the agent this machine reports for the caller's Codex
    /// thread or in its pane, else the one of this machine's sessions that holds the caller's
    /// pane, of the server the listing names.
    pub(crate) fn session<'a>(
        &self,
        agents: &'a AgentStatuses,
        panes: &'a PaneListing,
    ) -> Option<&'a SessionName> {
        if let Some(agent) = self.codex_agent(agents) {
            return Some(&agent.session);
        }
        let pane = self.pane_on(agents, panes)?;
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

    /// The Codex agent this machine tracks for a conversation the request names.
    fn codex_agent<'a>(&self, agents: &'a AgentStatuses) -> Option<&'a AgentStatus> {
        self.codex_conversations.iter().find_map(|conversation| {
            agents.as_slice().iter().find(|agent| {
                agent.thread.harness == AgentHarness::Codex
                    && agent.thread.conversation == *conversation
            })
        })
    }
}

#[cfg(test)]
mod tests {
    use mimux_models::agents::AgentActivity;
    use serde_json::{Value, json};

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

    fn in_tmux(pane: u32) -> CallerEnvironment {
        CallerEnvironment {
            panes: AgentReportPanes::tmux(SOCKET, TerminalPaneId::new(pane)),
        }
    }

    fn in_herdr_core(terminal: u32) -> CallerEnvironment {
        CallerEnvironment {
            panes: AgentReportPanes::herdr_core(CORE, TerminalPaneId::new(terminal)),
        }
    }

    fn outside() -> CallerEnvironment {
        CallerEnvironment {
            panes: AgentReportPanes::default(),
        }
    }

    fn meta(value: Value) -> RequestMetaObject {
        serde_json::from_value(value).unwrap()
    }

    fn no_meta() -> RequestMetaObject {
        RequestMetaObject::default()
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

    fn codex_agent(conversation: &str, session: &str, pane: u32) -> AgentStatus {
        let mut agent = fixtures::agent(conversation, session, pane, AgentActivity::Working);
        agent.thread.harness = AgentHarness::Codex;
        agent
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
        let session = |environment: CallerEnvironment, panes: &PaneListing| {
            environment
                .caller(&no_meta())
                .session(&agents, panes)
                .map(ToString::to_string)
        };
        let own = listing(Some(ListedServer::Tmux(SOCKET.to_owned())));

        assert_eq!(session(in_tmux(3), &own).as_deref(), Some("reported"));
        assert_eq!(session(in_tmux(5), &own).as_deref(), Some("other"));
        assert_eq!(
            session(in_tmux(5), &listing(None)).as_deref(),
            Some("other")
        );
        assert_eq!(session(in_tmux(9), &own), None);
        assert_eq!(session(outside(), &own), None);

        let another_server = listing(Some(ListedServer::Tmux("/tmp/tmux-1000/work".to_owned())));
        assert_eq!(session(in_tmux(5), &another_server), None);
        assert_eq!(session(in_tmux(3), &another_server), None);
    }

    #[test]
    fn a_codex_caller_is_the_agent_of_the_thread_its_request_names() {
        let agents = AgentStatuses::try_new(vec![
            codex_agent("thread-daemon", "starter", 3),
            codex_agent("thread-own", "own", 5),
            fixtures::agent("thread-elsewhere", "claude", 4, AgentActivity::Working),
        ])
        .unwrap();
        let own = listing(Some(ListedServer::Tmux(SOCKET.to_owned())));
        // The daemon that runs the MCP server started in pane 3, whose agent is another thread.
        let daemon = in_tmux(3);
        let place = |request: RequestMetaObject| {
            let caller = daemon.caller(&request);
            (
                caller.pane(&agents, &own).map(|pane| pane.to_string()),
                caller.pane_on(&agents, &own),
                caller.session(&agents, &own).map(ToString::to_string),
            )
        };

        assert_eq!(
            place(meta(
                json!({"threadId": "thread-own", "sessionId": "thread-own"})
            )),
            (
                Some("pane %5".to_owned()),
                Some(TerminalPaneId::new(5)),
                Some("own".to_owned())
            )
        );
        assert_eq!(
            place(meta(
                json!({"threadId": "subagent", "sessionId": "thread-own"})
            ))
            .2,
            Some("own".to_owned()),
            "a subagent's call belongs to its main thread"
        );
        assert_eq!(
            place(meta(json!({"threadId": "thread-elsewhere"}))).2,
            Some("starter".to_owned()),
            "only a Codex agent answers for a Codex thread"
        );
        for request in [
            no_meta(),
            meta(json!({"threadId": "untracked"})),
            meta(json!({"threadId": "../not an id"})),
        ] {
            assert_eq!(
                place(request),
                (
                    Some("pane %3".to_owned()),
                    Some(TerminalPaneId::new(3)),
                    Some("starter".to_owned())
                ),
                "without a tracked thread the environment places the caller"
            );
        }

        let outside = outside();
        let caller = outside.caller(&meta(json!({"threadId": "thread-own"})));
        assert!(caller.is_locatable());
        assert_eq!(
            caller
                .pane(
                    &agents,
                    &listing(Some(ListedServer::HerdrCore(CORE.to_owned())))
                )
                .map(|pane| pane.to_string())
                .as_deref(),
            Some("terminal t5")
        );
        assert!(!outside.caller(&no_meta()).is_locatable());
    }

    #[test]
    fn a_caller_in_a_herdr_core_terminal_finds_its_session_on_that_core() {
        let agents = AgentStatuses::try_new(Vec::new()).unwrap();
        let core = listing(Some(ListedServer::HerdrCore(CORE.to_owned())));
        let tmux = listing(Some(ListedServer::Tmux(SOCKET.to_owned())));
        let session = |environment: CallerEnvironment, panes: &PaneListing| {
            environment
                .caller(&no_meta())
                .session(&agents, panes)
                .map(ToString::to_string)
        };

        assert_eq!(session(in_herdr_core(4), &core).as_deref(), Some("other"));
        assert_eq!(session(in_herdr_core(4), &tmux), None);
        assert_eq!(session(in_tmux(4), &core), None);
        assert_eq!(
            in_herdr_core(20)
                .caller(&no_meta())
                .environment_pane()
                .map(|pane| pane.to_string())
                .as_deref(),
            Some("terminal t1b")
        );
        assert_eq!(
            in_tmux(3)
                .caller(&no_meta())
                .environment_pane()
                .map(|pane| pane.to_string())
                .as_deref(),
            Some("pane %3")
        );
    }
}
