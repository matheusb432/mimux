//! The panes of a machine's tmux or herdr-core sessions, as the session tools show them.

use mimux_client::{MimuxClient, host_request};
use mimux_models::{RemoteHost, SessionName, terminal_activity::TerminalPaneId};
use mimux_wire::pb;

use crate::ToolError;

/// A machine's sessions and their panes.
#[derive(Default)]
pub(crate) struct PaneListing {
    pub(crate) sessions: Vec<SessionPanes>,
    /// The server that runs them, when the machine's Mimux names it.
    pub(crate) server: Option<ListedServer>,
}

/// A multiplexer server by the socket a process in one of its panes finds in its environment.
pub(crate) enum ListedServer {
    /// `TMUX`'s socket.
    Tmux(String),
    /// `HC_TERMINAL_SOCKET`.
    HerdrCore(String),
}

/// One session and its panes, by window and then position.
pub(crate) struct SessionPanes {
    pub(crate) session: SessionName,
    /// The clients attached to the session, such as the terminal tabs that show it.
    pub(crate) attached_clients: u32,
    pub(crate) panes: Vec<Pane>,
}

pub(crate) struct Pane {
    pub(crate) id: TerminalPaneId,
    /// Whether the session shows this pane.
    pub(crate) active: bool,
    /// The foreground process as the multiplexer names it; empty when it names none.
    pub(crate) command: String,
    pub(crate) directory: Option<String>,
}

impl SessionPanes {
    /// The pane the session shows.
    pub(crate) fn active(&self) -> Option<&Pane> {
        self.panes.iter().find(|pane| pane.active)
    }
}

/// Every pane of this machine's sessions, or of `host`'s through its own Mimux.
pub(crate) async fn list(
    client: &MimuxClient,
    host: Option<&RemoteHost>,
) -> Result<PaneListing, ToolError> {
    let response = client
        .terminal_sessions()
        .list_terminal_panes(host_request(pb::ListTerminalPanesRequest {
            host: host.map(ToString::to_string),
        }))
        .await
        .map_err(ToolError::rpc)?
        .into_inner();
    let sessions = response
        .sessions
        .into_iter()
        .map(decode)
        .collect::<Option<Vec<_>>>()
        .ok_or(ToolError::InvalidResponse {
            what: "panes",
            source: mimux_wire::DecodeModelError::InvalidField("session_name"),
        })?;
    let server = response
        .tmux_socket_path
        .map(ListedServer::Tmux)
        .or_else(|| response.herdr_core_socket_path.map(ListedServer::HerdrCore));
    Ok(PaneListing { sessions, server })
}

fn decode(session: pb::TerminalSessionPanes) -> Option<SessionPanes> {
    Some(SessionPanes {
        session: SessionName::try_new(session.session_name).ok()?,
        attached_clients: session.attached_clients,
        panes: session
            .panes
            .into_iter()
            .map(|pane| Pane {
                id: TerminalPaneId::new(pane.pane_id),
                active: pane.active,
                command: pane.foreground_command,
                directory: pane.current_directory,
            })
            .collect(),
    })
}
