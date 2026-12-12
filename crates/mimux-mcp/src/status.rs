//! What an agent checks first: whether mimux-server answers, where it logs, which hosts it
//! reaches, whether mimux-gui runs, and where the caller itself runs.

use std::{fmt::Write as _, path::PathBuf};

use mimux_client::{local_server, request};
use mimux_models::{
    RemoteHostSessions, SessionName, connections::ConfiguredServerPort,
    system_settings::TerminalShellLifecycle,
};
use mimux_wire::pb;
use tonic::Code;

use crate::{
    ToolError,
    caller::{Caller, CallerPane},
    connection::{Connection, Server},
    panes, vocabulary,
};

pub(crate) async fn execute(server: &Server, caller: &Caller<'_>, client: Option<&str>) -> String {
    let port = server.port();
    let reachable = match server.connect().await {
        Ok(connection) => read_server(&connection, caller).await,
        Err(error) => Err(error.to_string()),
    };
    let gui = match &port {
        Ok(port) => gui_state(*port).await,
        Err(_) => GuiState::Unknown("the port is unknown".to_owned()),
    };
    let (pane, session) = match &reachable {
        Ok(server) => (server.caller_pane, server.caller_session.clone()),
        Err(_) => (caller.environment_pane(), None),
    };
    render(&Report {
        version: env!("CARGO_PKG_VERSION"),
        port: port.map_err(|error| error.to_string()),
        server: reachable,
        log: local_server::server_log_path().map_err(|error| error.to_string()),
        gui,
        caller: CallerReport {
            client,
            pane,
            session,
        },
    })
}

/// What the server reports, or why it is unreachable: the connection opened by an earlier call
/// outlives the server, so its settings request decides.
async fn read_server(connection: &Connection, caller: &Caller<'_>) -> Result<ServerReport, String> {
    let settings = connection
        .client
        .system_settings()
        .get_system_settings(request(pb::GetSystemSettingsRequest {}))
        .await;
    if let Err(status) = &settings
        && !server_answered(status)
    {
        return Err(ToolError::rpc(status.clone()).to_string());
    }
    let multiplexer = settings
        .map_err(ToolError::rpc)
        .and_then(|response| {
            let settings = response.into_inner().settings.unwrap_or_default();
            mimux_wire::decode_terminal_shell_lifecycle(settings.active_terminal_shell_lifecycle)
                .map_err(|source| ToolError::InvalidResponse {
                    what: "settings",
                    source,
                })
        })
        .map_err(|error| error.to_string());
    let hosts = connection
        .client
        .terminal_sessions()
        .list_terminal_sessions(request(pb::ListTerminalSessionsRequest {}))
        .await
        .map_err(ToolError::rpc)
        .and_then(|response| {
            response
                .into_inner()
                .remote_hosts
                .into_iter()
                .map(RemoteHostSessions::try_from)
                .collect::<Result<Vec<_>, _>>()
                .map_err(|source| ToolError::InvalidResponse {
                    what: "hosts",
                    source,
                })
        })
        .map_err(|error| error.to_string());
    let (caller_pane, caller_session) = if caller.is_locatable() {
        locate_caller(connection, caller).await
    } else {
        (None, None)
    };
    Ok(ServerReport {
        multiplexer,
        hosts,
        caller_pane,
        caller_session,
    })
}

/// Whether a failed request reached a server that answered it: the transport fails a request
/// that a stopped or stalled server never answers as unavailable, cancelled, unknown, or past its
/// deadline, without the details the server attaches to its own failures.
fn server_answered(status: &tonic::Status) -> bool {
    !status.details().is_empty()
        || !matches!(
            status.code(),
            Code::Unavailable | Code::Cancelled | Code::Unknown | Code::DeadlineExceeded
        )
}

/// The caller's pane and session, which the agent the server tracks for the caller's Codex
/// thread or in its pane names, or else the local session that holds the pane; the direct-shell
/// lifecycle lists no panes.
async fn locate_caller(
    connection: &Connection,
    caller: &Caller<'_>,
) -> (Option<CallerPane>, Option<SessionName>) {
    let agents = async {
        let feeds = connection.feeds().await.ok()?;
        let agents = feeds.agents(true).await;
        feeds.close().await;
        agents.ok()
    };
    let (agents, panes) = tokio::join!(agents, panes::list(&connection.client, None));
    let agents = agents.map_or_default(|agents| agents.local);
    let panes = panes.unwrap_or_default();
    (
        caller.pane(&agents, &panes),
        caller.session(&agents, &panes).cloned(),
    )
}

#[cfg(target_os = "linux")]
async fn gui_state(port: ConfiguredServerPort) -> GuiState {
    match mimux_client::desktop_bus::is_running(port).await {
        Ok(true) => GuiState::Running,
        Ok(false) => GuiState::NotRunning,
        Err(error) => GuiState::Unknown(format!("the session bus failed: {error}")),
    }
}

#[cfg(not(target_os = "linux"))]
async fn gui_state(_port: ConfiguredServerPort) -> GuiState {
    GuiState::Unknown("mimux-gui runs only on Linux".to_owned())
}

struct Report<'a> {
    version: &'a str,
    port: Result<ConfiguredServerPort, String>,
    server: Result<ServerReport, String>,
    log: Result<PathBuf, String>,
    gui: GuiState,
    caller: CallerReport<'a>,
}

struct ServerReport {
    multiplexer: Result<TerminalShellLifecycle, String>,
    hosts: Result<Vec<RemoteHostSessions>, String>,
    caller_pane: Option<CallerPane>,
    caller_session: Option<SessionName>,
}

enum GuiState {
    Running,
    NotRunning,
    Unknown(String),
}

struct CallerReport<'a> {
    client: Option<&'a str>,
    pane: Option<CallerPane>,
    session: Option<SessionName>,
}

fn render(report: &Report<'_>) -> String {
    let mut text = String::new();
    match &report.server {
        Ok(_) => text.push_str("server: reachable\n"),
        Err(reason) => {
            let _ = writeln!(text, "server: unreachable: {reason}");
        }
    }
    let _ = writeln!(text, "version: {}", report.version);
    match &report.port {
        Ok(port) => {
            let _ = writeln!(text, "port: {port}");
        }
        Err(reason) => {
            let _ = writeln!(text, "port: unknown: {reason}");
        }
    }
    if let Ok(server) = &report.server {
        render_server(server, &mut text);
    }
    match &report.log {
        Ok(path) => {
            let _ = writeln!(text, "log: {}", path.display());
        }
        Err(reason) => {
            let _ = writeln!(text, "log: unknown: {reason}");
        }
    }
    match &report.gui {
        GuiState::Running => text.push_str("gui: running\n"),
        GuiState::NotRunning => text.push_str("gui: not running\n"),
        GuiState::Unknown(reason) => {
            let _ = writeln!(text, "gui: unknown: {reason}");
        }
    }
    let _ = writeln!(text, "caller: {}", caller_text(&report.caller));
    text
}

fn render_server(server: &ServerReport, text: &mut String) {
    match &server.multiplexer {
        Ok(lifecycle) => {
            let _ = writeln!(text, "multiplexer: {}", lifecycle.as_str());
        }
        Err(reason) => {
            let _ = writeln!(text, "multiplexer: unknown: {reason}");
        }
    }
    match &server.hosts {
        Ok(hosts) => {
            for host in hosts {
                let _ = writeln!(text, "host: {}", vocabulary::host_text(host));
            }
        }
        Err(reason) => {
            let _ = writeln!(text, "hosts: unknown: {reason}");
        }
    }
}

fn caller_text(caller: &CallerReport<'_>) -> String {
    let place = match (&caller.session, caller.pane) {
        (Some(session), Some(pane)) => format!("in session {session}, {pane}"),
        (None, Some(pane)) => format!("in {pane}"),
        (_, None) => "outside tmux and herdr-core".to_owned(),
    };
    match caller.client {
        Some(client) => format!("{client} {place}"),
        None => place,
    }
}

#[cfg(test)]
mod tests {
    use mimux_models::{
        RemoteHost, RemoteHostConnection, RemoteHostListing, system_settings::TerminalMultiplexer,
        terminal_activity::TerminalPaneId,
    };

    use super::*;

    fn host(name: &str, listing: RemoteHostListing) -> RemoteHostSessions {
        RemoteHostSessions {
            host: RemoteHost::try_new(name.to_owned()).unwrap(),
            listing,
            connection: RemoteHostConnection::default(),
            wake: mimux_models::RemoteHostWake::default(),
            wakeable_hosts: Vec::new(),
        }
    }

    #[test]
    fn a_reachable_server_reports_its_multiplexer_hosts_and_the_callers_session() {
        let report = Report {
            version: "0.1.0",
            port: Ok(ConfiguredServerPort::DEFAULT),
            server: Ok(ServerReport {
                multiplexer: Ok(TerminalShellLifecycle::Multiplexer(
                    TerminalMultiplexer::Tmux,
                )),
                hosts: Ok(vec![
                    host("gus", RemoteHostListing::Running(Vec::new())),
                    host(
                        "nas",
                        RemoteHostListing::Unreachable {
                            cause: mimux_models::RemoteHostUnavailableCause::NotAnswering,
                            reason: "ssh: connect to host nas\nport 22: refused".to_owned(),
                            last_known_sessions: Vec::new(),
                        },
                    ),
                    host("lab", RemoteHostListing::Pending),
                ]),
                caller_pane: None,
                caller_session: None,
            }),
            log: Ok(PathBuf::from("/state/mimux/logs/mimux-server.jsonl")),
            gui: GuiState::Running,
            caller: CallerReport {
                client: Some("claude-code"),
                pane: Some(CallerPane::Tmux(TerminalPaneId::new(3))),
                session: Some(SessionName::try_new("mux".to_owned()).unwrap()),
            },
        };

        assert_eq!(
            render(&report),
            "server: reachable\nversion: 0.1.0\nport: 7681\nmultiplexer: tmux\n\
             host: gus online\nhost: nas not answering: ssh: connect to host nas port 22: refused\n\
             host: lab pending\nlog: /state/mimux/logs/mimux-server.jsonl\ngui: running\n\
             caller: claude-code in session mux, pane %3\n"
        );
    }

    #[test]
    fn only_failures_the_server_answered_count_as_reaching_it() {
        use prost::Message as _;

        let detail = mimux_wire::pb::ErrorDetail {
            reason: pb::ErrorReason::TerminalUnavailable.into(),
            ..mimux_wire::pb::ErrorDetail::default()
        };
        for unanswered in [
            tonic::Status::unavailable("tcp connect error: connection refused"),
            tonic::Status::cancelled("the connection closed"),
            tonic::Status::unknown("h2 protocol error"),
            tonic::Status::deadline_exceeded("timeout expired"),
        ] {
            assert!(!server_answered(&unanswered), "{unanswered:?}");
        }
        for answered in [
            tonic::Status::internal("the settings could not be read"),
            tonic::Status::with_details(
                Code::Unavailable,
                "the terminal panes are unavailable",
                detail.encode_to_vec().into(),
            ),
        ] {
            assert!(server_answered(&answered), "{answered:?}");
        }
    }

    #[test]
    fn an_unreachable_server_still_reports_local_facts() {
        let report = Report {
            version: "0.1.0",
            port: Ok(ConfiguredServerPort::DEFAULT),
            server: Err("connection refused; start it with `mimux up`".to_owned()),
            log: Err("the platform user state directory is unavailable".to_owned()),
            gui: GuiState::NotRunning,
            caller: CallerReport {
                client: None,
                pane: None,
                session: None,
            },
        };

        assert_eq!(
            render(&report),
            "server: unreachable: connection refused; start it with `mimux up`\n\
             version: 0.1.0\nport: 7681\n\
             log: unknown: the platform user state directory is unavailable\n\
             gui: not running\ncaller: outside tmux and herdr-core\n"
        );
    }
}
