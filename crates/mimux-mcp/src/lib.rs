//! Serves mimux to coding agents as a Model Context Protocol server on stdio.
//!
//! The agent owns the process: it starts `mimux mcp` for its session and closes stdin to end it.
//! Stdout carries only protocol messages; diagnostics go to stderr. The server connects to
//! mimux-server on the first call that needs it and retries a failed connection on the next, so
//! the tool list answers while mimux-server is down. Results are compact text.

mod agent_answer;
mod agent_dispatch;
mod agent_find;
mod caller;
mod connection;
#[cfg(test)]
mod fixtures;
mod gui;
mod monitor;
mod pane_target;
mod panes;
mod project;
mod schema;
mod session_find;
mod session_read;
mod session_run;
mod session_send;
mod status;
mod transcripts;
mod usage;
mod vocabulary;

use std::sync::Arc;

use caller::CallerEnvironment;
use connection::Server;
use mimux_client::{RpcError, RpcErrorKind, local_server::LocalServerError};
use mimux_models::connections::ConfiguredServerPort;
use mimux_wire::pb::ErrorReason;
use rmcp::{
    ErrorData, RoleServer, ServerHandler, ServiceExt as _,
    handler::server::{tool::ToolRouter, wrapper::Parameters},
    model::{CallToolResult, ContentBlock, Implementation, ServerCapabilities, ServerConfig},
    service::RequestContext,
    tool, tool_handler, tool_router,
    transport::stdio,
};

/// Server guidance shown to every agent; Codex shows only the first line before tool search.
const INSTRUCTIONS: &str = "\
mimux owns this box's terminal sessions (tmux or herdr-core), the Claude Code and Codex agents in them, and the mimux-gui window: find them with session_find and agent_find, read and type into panes with session_read and session_send, and run commands with session_run.
Start or resume Claude Code and Codex with agent_dispatch rather than typing commands; answer a waiting agent with agent_answer; status reports the server, hosts, and your session.
Use gui only when the user asks to change the window; admin (projects, profiles, settings, deleting sessions) stays on the CLI: run `mimux <command> --json`, listed by `mimux --help`.
Record resource usage with monitor, waiting on long recordings with `mimux monitor wait ID` as a background process.";

#[derive(Debug, thiserror::Error)]
pub enum RunError {
    #[error("the MCP handshake failed: {0}")]
    Initialize(#[source] Box<rmcp::service::ServerInitializeError>),
    #[error("the MCP service stopped unexpectedly: {0}")]
    Service(#[source] tokio::task::JoinError),
}

/// Serves MCP requests on stdio until the agent closes the channel, reaching mimux-server on
/// `port`, or on the port the configuration selects as the CLI does when it is `None`.
pub async fn run(port: Option<ConfiguredServerPort>) -> Result<(), RunError> {
    let tools = Tools::new(Server::new(port), CallerEnvironment::from_environment());
    let service = tools
        .serve(stdio())
        .await
        .map_err(|error| RunError::Initialize(Box::new(error)))?;
    service.waiting().await.map_err(RunError::Service)?;
    Ok(())
}

/// A failed call, shown to the agent with what it can do next.
#[derive(Debug, thiserror::Error)]
enum ToolError {
    #[error("{0}; fix the Mimux configuration, then retry")]
    Configuration(#[source] LocalServerError),
    #[error(
        "cannot reach mimux-server on port {port}: {source}; `mimux status` reports why, and `mimux up` starts it"
    )]
    Connect {
        port: ConfiguredServerPort,
        #[source]
        source: LocalServerError,
    },
    #[error("{}", rpc_message(.0))]
    Rpc(RpcError),
    /// A run whose answer did not arrive, which may have typed its command.
    #[error(
        "{}; the command may have run, so check the session with session_find and session_read before running it again",
        rpc_text(.0)
    )]
    RunUncertain(RpcError),
    #[error("the {feed} feed failed: {source}; retry, or see `mimux status`")]
    Stream {
        feed: &'static str,
        #[source]
        source: mimux_client::streaming::StreamError,
    },
    #[error("the {0} feed sent nothing in time; retry, or see `mimux status`")]
    StreamTimeout(&'static str),
    #[error("the {0} feed closed before it sent anything; retry")]
    StreamClosed(&'static str),
    #[error("the {0} feed closed early; retry")]
    StreamEnded(&'static str),
    #[error(
        "mimux-server sent invalid {what}: {source}; it may be another version than `mimux mcp`"
    )]
    InvalidResponse {
        what: &'static str,
        #[source]
        source: mimux_wire::DecodeModelError,
    },
    /// The call's arguments do not fit the tool; the message says which.
    #[error("{0}")]
    InvalidInput(String),
    /// The call names something mimux refuses to act on; the message says why and what to do.
    #[error("{0}")]
    Refused(String),
}

impl ToolError {
    fn rpc(status: tonic::Status) -> Self {
        Self::Rpc(RpcError::from(status))
    }
}

fn rpc_message(error: &RpcError) -> String {
    if let Some(unavailable) = host_unavailable(error) {
        return format!(
            "{}; status shows when {} answers again, then retry",
            vocabulary::host_unavailable_text(&unavailable),
            unavailable.host()
        );
    }
    let hint = match (error.reason(), error.kind()) {
        (Some(ErrorReason::TerminalCommandNotTyped), _) => {
            "read it with session_read before running the command again"
        }
        (Some(ErrorReason::TerminalShellNotPosix), _) => {
            "pick a session idle at a POSIX shell such as bash or zsh"
        }
        (Some(ErrorReason::TerminalSessionBusy), _) => {
            "read it with session_read, and retry once it waits at its shell"
        }
        (Some(ErrorReason::AgentDialogOpen), _) => {
            "read the agent's pane with session_read and finish the dialog with session_send"
        }
        (Some(ErrorReason::AgentDialogNotShown), _) => {
            "read the agent again with agent_find and answer the dialog it waits on now"
        }
        (_, kind) => kind_hint(kind),
    };
    format!("{}; {hint}", rpc_text(error))
}

const fn kind_hint(kind: RpcErrorKind) -> &'static str {
    match kind {
        RpcErrorKind::NotFound => "check the name with project, session_find, or agent_find",
        RpcErrorKind::InvalidArgument => "correct the arguments",
        RpcErrorKind::Conflict => "read the current state again before retrying",
        RpcErrorKind::Unavailable => "retry, or see `mimux status`",
        RpcErrorKind::Unexpected => "the server log that status names has details",
    }
}

/// The host a refusal names as not answering, with why as far as the serving box can tell.
fn host_unavailable(error: &RpcError) -> Option<mimux_models::RemoteHostUnavailable> {
    error
        .detail()
        .filter(|_| error.reason() == Some(ErrorReason::HostUnavailable))
        .and_then(|detail| detail.host_unavailable.clone())
        .and_then(|unavailable| mimux_models::RemoteHostUnavailable::try_from(unavailable).ok())
}

/// What the server said failed, or the failure's status when it said nothing.
fn rpc_text(error: &RpcError) -> String {
    match error.message() {
        "" => error.to_string(),
        message => message.to_owned(),
    }
}

#[derive(Clone)]
struct Tools {
    server: Arc<Server>,
    caller: Arc<CallerEnvironment>,
    tool_router: ToolRouter<Self>,
}

impl Tools {
    fn new(server: Server, caller: CallerEnvironment) -> Self {
        let mut tool_router = Self::tool_router();
        for route in tool_router.map.values_mut() {
            schema::compact(Arc::make_mut(&mut route.attr.input_schema));
        }
        Self {
            server: Arc::new(server),
            caller: Arc::new(caller),
            tool_router,
        }
    }
}

fn respond(outcome: Result<String, ToolError>) -> CallToolResult {
    match outcome {
        Ok(text) => CallToolResult::success(vec![ContentBlock::text(text)]),
        Err(error) => CallToolResult::error(vec![ContentBlock::text(error.to_string())]),
    }
}

#[tool_router]
impl Tools {
    #[tool(
        description = "Report whether mimux-server answers, its version, port, multiplexer, hosts, and log, whether mimux-gui runs, and your session.",
        annotations(read_only_hint = true)
    )]
    async fn status(
        &self,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, ErrorData> {
        let client = context.client_info().map(|info| info.name);
        Ok(respond(Ok(status::execute(
            &self.server,
            &self.caller.caller(&context.meta),
            client.as_deref(),
        )
        .await)))
    }

    #[tool(
        description = "List projects, or show one with its directory, main session, paused state, and profiles.",
        annotations(read_only_hint = true)
    )]
    async fn project(
        &self,
        Parameters(parameters): Parameters<project::Parameters>,
    ) -> Result<CallToolResult, ErrorData> {
        Ok(respond(project::execute(&self.server, parameters).await))
    }

    #[tool(
        description = "List terminal sessions here and on configured hosts with their project, liveness, saved tab, shown pane, and agents.",
        annotations(read_only_hint = true)
    )]
    async fn session_find(
        &self,
        Parameters(parameters): Parameters<session_find::Parameters>,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, ErrorData> {
        let caller = self.caller.caller(&context.meta);
        Ok(respond(
            session_find::execute(&self.server, &caller, parameters).await,
        ))
    }

    #[tool(
        description = "Read a pane's screen, or its last lines, as plain text.",
        annotations(read_only_hint = true)
    )]
    async fn session_read(
        &self,
        Parameters(parameters): Parameters<session_read::Parameters>,
    ) -> Result<CallToolResult, ErrorData> {
        Ok(respond(
            session_read::execute(&self.server, parameters).await,
        ))
    }

    #[tool(description = "Type text and tmux keys into a pane, whatever program runs there.")]
    async fn session_send(
        &self,
        Parameters(parameters): Parameters<session_send::Parameters>,
    ) -> Result<CallToolResult, ErrorData> {
        Ok(respond(
            session_send::execute(&self.server, parameters).await,
        ))
    }

    #[tool(
        description = "Run a command line in a new project or scratch session, or one idle at its shell."
    )]
    async fn session_run(
        &self,
        Parameters(parameters): Parameters<session_run::Parameters>,
    ) -> Result<CallToolResult, ErrorData> {
        Ok(respond(
            session_run::execute(&self.server, parameters).await,
        ))
    }

    #[tool(
        description = "List live Claude Code and Codex agents with their activity and pending prompts, or closed threads.",
        annotations(read_only_hint = true)
    )]
    async fn agent_find(
        &self,
        Parameters(parameters): Parameters<agent_find::Parameters>,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, ErrorData> {
        let caller = self.caller.caller(&context.meta);
        Ok(respond(
            agent_find::execute(&self.server, &caller, parameters).await,
        ))
    }

    #[tool(description = "Start Claude Code or Codex, or resume one, then await its report.")]
    async fn agent_dispatch(
        &self,
        Parameters(parameters): Parameters<agent_dispatch::Parameters>,
    ) -> Result<CallToolResult, ErrorData> {
        Ok(respond(
            agent_dispatch::execute(&self.server, parameters).await,
        ))
    }

    #[tool(
        description = "Answer a waiting Claude Code agent you dispatched or the user named, or retry its failed turn."
    )]
    async fn agent_answer(
        &self,
        Parameters(parameters): Parameters<agent_answer::Parameters>,
    ) -> Result<CallToolResult, ErrorData> {
        Ok(respond(
            agent_answer::execute(&self.server, parameters).await,
        ))
    }

    #[tool(
        description = "Report each Claude and Codex account's 5-hour and 7-day usage and when they reset.",
        annotations(read_only_hint = true)
    )]
    async fn usage(&self) -> Result<CallToolResult, ErrorData> {
        Ok(respond(usage::execute(&self.server).await))
    }

    #[tool(
        description = "List, search, or show this box's Claude Code and Codex sessions with their time, tokens, tool errors, prompts, and answers.",
        annotations(read_only_hint = true)
    )]
    async fn transcripts(
        &self,
        Parameters(parameters): Parameters<transcripts::Parameters>,
    ) -> Result<CallToolResult, ErrorData> {
        Ok(respond(
            transcripts::execute(&self.server, parameters).await,
        ))
    }

    #[tool(
        description = "Record or snapshot this box's resource usage, or read browser connection reports."
    )]
    async fn monitor(
        &self,
        Parameters(parameters): Parameters<monitor::Parameters>,
    ) -> Result<CallToolResult, ErrorData> {
        Ok(respond(monitor::execute(&self.server, parameters).await))
    }

    #[tool(
        description = "Read or change the running mimux-gui window's tabs and profile; use it only when the user asks to change the window."
    )]
    async fn gui(
        &self,
        Parameters(parameters): Parameters<gui::Parameters>,
    ) -> Result<CallToolResult, ErrorData> {
        Ok(respond(gui::execute(&self.server, parameters).await))
    }
}

#[expect(
    clippy::unused_async_trait_impl,
    reason = "rmcp's tool_handler expands handler methods without awaits"
)]
#[tool_handler(router = self.tool_router)]
impl ServerHandler for Tools {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new("mimux", env!("CARGO_PKG_VERSION")))
            .with_instructions(INSTRUCTIONS)
    }
}

#[cfg(test)]
mod tests {
    use serde::de::DeserializeOwned;
    use serde_json::{Value, json};

    use super::*;

    /// Whether decoding `arguments`, which hold one field the tool does not take, fails.
    fn refuses<Parameters: DeserializeOwned>(arguments: Value) -> bool {
        serde_json::from_value::<Parameters>(arguments).is_err()
    }

    #[test]
    fn refused_runs_say_what_to_do_instead_of_retrying() {
        use prost::Message as _;

        let failed = |code, message: &str, reason: ErrorReason| {
            let detail = mimux_wire::pb::ErrorDetail {
                reason: reason.into(),
                ..mimux_wire::pb::ErrorDetail::default()
            };
            ToolError::rpc(tonic::Status::with_details(
                code,
                message,
                detail.encode_to_vec().into(),
            ))
            .to_string()
        };

        assert_eq!(
            failed(
                tonic::Code::Aborted,
                "session mux-1 started, but the command was not typed into it",
                ErrorReason::TerminalCommandNotTyped,
            ),
            "session mux-1 started, but the command was not typed into it; read it with \
             session_read before running the command again"
        );
        assert_eq!(
            failed(
                tonic::Code::FailedPrecondition,
                "session mux reads commands with fish, which is not a POSIX-family shell",
                ErrorReason::TerminalShellNotPosix,
            ),
            "session mux reads commands with fish, which is not a POSIX-family shell; pick a \
             session idle at a POSIX shell such as bash or zsh"
        );
        assert_eq!(
            failed(
                tonic::Code::FailedPrecondition,
                "session mux runs `cargo` rather than a shell",
                ErrorReason::TerminalSessionBusy,
            ),
            "session mux runs `cargo` rather than a shell; read it with session_read, and retry \
             once it waits at its shell"
        );
        assert_eq!(
            failed(
                tonic::Code::FailedPrecondition,
                "the answer was typed, but the agent's question dialog is still open",
                ErrorReason::AgentDialogOpen,
            ),
            "the answer was typed, but the agent's question dialog is still open; read the \
             agent's pane with session_read and finish the dialog with session_send"
        );
        assert_eq!(
            failed(
                tonic::Code::FailedPrecondition,
                "the agent's terminal shows another dialog than the one answered",
                ErrorReason::AgentDialogNotShown,
            ),
            "the agent's terminal shows another dialog than the one answered; read the agent \
             again with agent_find and answer the dialog it waits on now"
        );
    }

    #[test]
    fn a_refusal_on_a_host_that_does_not_answer_says_why_and_to_wait_for_it() {
        use prost::Message as _;

        let unavailable = mimux_models::RemoteHostUnavailable::new(
            mimux_models::RemoteHost::try_new("nas".to_owned()).unwrap(),
            "Tailscale holds nas as offline".to_owned(),
            mimux_models::RemoteHostUnavailableCause::AsleepOrOff,
            mimux_models::RemoteHostConnection::default(),
        );
        let detail = mimux_wire::pb::ErrorDetail {
            reason: ErrorReason::HostUnavailable.into(),
            host_unavailable: Some(unavailable.into()),
            ..mimux_wire::pb::ErrorDetail::default()
        };
        let refused = ToolError::rpc(tonic::Status::with_details(
            tonic::Code::Unavailable,
            "nas is not answering",
            detail.encode_to_vec().into(),
        ));
        assert_eq!(
            refused.to_string(),
            "nas asleep or off: Tailscale holds nas as offline; status shows when nas answers \
             again, then retry"
        );
    }

    #[test]
    fn tools_that_act_refuse_fields_they_do_not_take() {
        assert!(refuses::<session_read::Parameters>(
            json!({"session": "mux", "line": 5})
        ));
        assert!(refuses::<session_send::Parameters>(
            json!({"session": "mux", "text": "ls", "enter": true})
        ));
        assert!(refuses::<session_run::Parameters>(
            json!({"session": "mux", "command": "ls", "busy": true})
        ));
        assert!(refuses::<agent_dispatch::Parameters>(
            json!({"project": "MUX", "tasks": "MUX-1"})
        ));
        assert!(refuses::<agent_answer::Parameters>(
            json!({"conversation": "c-1", "revision": 1, "answer": "allow", "text": "yes"})
        ));
        assert!(refuses::<agent_answer::Parameters>(json!({
            "conversation": "c-1",
            "revision": 1,
            "answer": "questions",
            "questions": [{"option": 0}],
        })));
        assert!(refuses::<gui::Parameters>(
            json!({"action": "open", "tab": "mux"})
        ));
        assert!(refuses::<monitor::Parameters>(
            json!({"action": "start", "hours": 2})
        ));
    }
}
