//! Serves pwf to coding agents as a Model Context Protocol server on stdio.
//!
//! The agent owns the process: it starts the child for its session and closes stdin to end it.
//! Stdout carries only protocol messages; diagnostics go to stderr. Results are compact text so
//! agents spend few tokens on them.

mod claims;
mod note_add;
mod project;
mod session_context;
mod task_add;
mod task_claim;
mod task_find;
mod task_get;
mod task_land;
mod task_update;
mod vocabulary;

use std::{collections::HashMap, sync::Arc, time::Duration};

use claims::{ClaimHolder, Claimant};
use pwf_client::{ClientError, ConnectError, PwfClient};
use pwf_models::{
    claim::ConversationId,
    session::{CodexThreadId, SessionLaunchContext},
};
use rmcp::{
    ErrorData, RoleServer, ServerHandler, ServiceExt,
    handler::server::{
        tool::{ToolCallContext, ToolRouter},
        wrapper::Parameters,
    },
    model::{
        CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, Implementation,
        ServerCapabilities, ServerConfig,
    },
    service::RequestContext,
    tool, tool_handler, tool_router,
    transport::stdio,
};
use session_context::SessionContext;
use tokio::sync::Mutex;

/// Server guidance shown to every agent; Codex shows only the first line before tool search.
const INSTRUCTIONS: &str = "\
pwf tracks tasks as Markdown files: read and edit a task's body, plan, and docs directly at the paths task_get returns.
Use tools for search, metadata, status, notes, and claims; claim a task before working on it, except those in your <pwf_task> blocks, which pwf has already claimed for you.
blocked_by lists direct prerequisites; done blockers are satisfied. Task IDs accept PWF-0001 or pwf1.
Close finished work with task_update status=done and a report (commits since the claim are recorded), or land a verified worktree on main and close its tasks with task_land.";

/// Makes Claude Code load a tool's schema when the session starts, sparing the tool search that
/// deferred tools need before their first call. Other clients ignore the key.
const TOOL_META_KEY_ALWAYS_LOAD: &str = "anthropic/alwaysLoad";

const SESSION_CONNECT_ATTEMPTS_MAX: u32 = 10;
/// The most Codex threads whose dispatch one process remembers; Codex's shared app-server daemon
/// can serve many threads through one MCP child.
const CODEX_THREADS_KNOWN_MAX: usize = 256;
const SESSION_CONNECT_DELAY: Duration = Duration::from_secs(1);

/// Serves MCP requests on stdio until the agent closes the channel.
///
/// A session launched by `pwf session` claims its tasks as soon as the server is reachable.
///
/// # Errors
///
/// Returns an error when the MCP handshake or transport fails.
pub async fn run() -> anyhow::Result<()> {
    let conversation_id = session_context::claude_conversation_id();
    let context = SessionContext::from_environment(conversation_id.as_ref());
    let tools = Tools::new(
        context.as_ref().map(|context| context.launch.clone()),
        conversation_id,
    );
    if let Some(context) = context {
        tokio::spawn(claim_session_tasks(tools.clone(), context));
    }
    let service = tools.serve(stdio()).await?;
    service.waiting().await?;
    Ok(())
}

/// Only a fresh dispatch may replace another holder; a resumed conversation keeps its baseline.
async fn claim_session_tasks(tools: Tools, context: SessionContext) {
    let base_commit = context.prepare_base_commit().await;
    let mut attempts = 0;
    let client = loop {
        match tools.client().await {
            Ok(client) => break client,
            Err(error) => {
                attempts += 1;
                if attempts >= SESSION_CONNECT_ATTEMPTS_MAX {
                    eprintln!("pwf-mcp: could not claim the session's tasks: {error}");
                    return;
                }
                tokio::time::sleep(SESSION_CONNECT_DELAY).await;
            }
        }
    };
    for task_id in context.launch.task_ids.iter() {
        let claimed = tools
            .claims
            .claim_with_base(
                client.clone(),
                task_id.to_string(),
                Claimant::from_session(&context.launch, tools.conversation_id.as_ref()),
                context.takeover,
                base_commit.clone(),
                None,
            )
            .await;
        if let Err(error) = claimed {
            eprintln!("pwf-mcp: could not claim {task_id}: {error}");
        }
    }
}

#[derive(Debug, thiserror::Error)]
enum ToolError {
    #[error(
        "Cannot connect to pwf-server. Run `pwf doctor` to identify the cause and recovery action."
    )]
    Connect(#[source] ConnectError),
    #[error("{}", client_error_message(.0))]
    Client(#[from] ClientError),
    #[error(
        "pwf-server did not answer, so the change may or may not have applied; check with task_get: {}",
        .0.message()
    )]
    OutcomeUnknown(#[source] pwf_client::Status),
    #[error("{0}")]
    InvalidInput(String),
    #[error("task claim cancelled")]
    ClaimCancelled,
    #[error("pwf-server returned an unexpected response: {0}")]
    UnexpectedResponse(&'static str),
    #[error("{0}")]
    Land(#[from] pwf_land::LandError),
}

fn client_error_message(error: &ClientError) -> String {
    match error {
        ClientError::Rpc(status) => status.message().to_string(),
        other => other.to_string(),
    }
}

#[derive(Clone)]
struct Tools {
    /// Connected on first use; a failed connection is retried by the next call.
    client: Arc<Mutex<Option<Arc<PwfClient>>>>,
    claims: Arc<ClaimHolder>,
    /// Present when `pwf session` launched this agent.
    session: Option<SessionLaunchContext>,
    /// The Claude conversation this process serves, named in its claims.
    conversation_id: Option<ConversationId>,
    /// Each Codex thread a call named, with the dispatch pwf recorded when it launched that
    /// thread, or `None` for a thread pwf did not launch.
    codex_threads: Arc<Mutex<HashMap<CodexThreadId, Option<SessionLaunchContext>>>>,
    tool_router: ToolRouter<Self>,
}

/// The dispatch of the Codex thread a tool call came from, which pwf launched.
#[derive(Clone)]
struct CodexThreadSession(SessionLaunchContext);

impl Tools {
    fn new(session: Option<SessionLaunchContext>, conversation_id: Option<ConversationId>) -> Self {
        Self {
            client: Arc::default(),
            claims: Arc::default(),
            session,
            conversation_id,
            codex_threads: Arc::default(),
            tool_router: Self::tool_router_always_loaded(),
        }
    }

    fn tool_router_always_loaded() -> ToolRouter<Self> {
        let mut router = Self::tool_router();
        for route in router.map.values_mut() {
            route
                .attr
                .meta
                .get_or_insert_default()
                .insert(TOOL_META_KEY_ALWAYS_LOAD.to_owned(), true.into());
        }
        router
    }

    /// The dispatch of the first of `threads` that pwf launched. A dispatch other than the one
    /// this process started with claims its tasks again, once per thread.
    async fn codex_thread_session(
        &self,
        threads: Vec<CodexThreadId>,
    ) -> Option<SessionLaunchContext> {
        let mut known = self.codex_threads.lock().await;
        for thread in threads {
            let launch = match known.get(&thread) {
                Some(launch) => launch.clone(),
                None => self.learn_codex_thread(&mut known, thread),
            };
            if launch.is_some() {
                return launch;
            }
        }
        None
    }

    fn learn_codex_thread(
        &self,
        known: &mut HashMap<CodexThreadId, Option<SessionLaunchContext>>,
        thread: CodexThreadId,
    ) -> Option<SessionLaunchContext> {
        let launch = session_context::codex_thread_launch(&thread);
        if let Some(launch) = &launch
            && self.session.as_ref() != Some(launch)
        {
            tokio::spawn(claim_session_tasks(
                self.clone(),
                SessionContext::restored_codex(launch.clone()),
            ));
        }
        if known.len() < CODEX_THREADS_KNOWN_MAX {
            known.insert(thread, launch.clone());
        }
        launch
    }

    /// Claims as the calling Codex thread's dispatch, else as the dispatched session this process
    /// started with, otherwise as the connected agent.
    fn claimant(&self, context: &RequestContext<RoleServer>) -> Claimant {
        let conversation_id = self.conversation_id.as_ref();
        let session = context
            .extensions
            .get::<CodexThreadSession>()
            .map(|thread| &thread.0)
            .or(self.session.as_ref());
        session.map_or_else(
            || {
                Claimant::from_client_name(
                    context
                        .client_info()
                        .as_ref()
                        .map(|info| info.name.as_str()),
                    conversation_id,
                )
            },
            |session| Claimant::from_session(session, conversation_id),
        )
    }

    async fn client(&self) -> Result<Arc<PwfClient>, ToolError> {
        let mut client = self.client.lock().await;
        if let Some(client) = client.as_ref() {
            return Ok(client.clone());
        }
        let connected = Arc::new(
            PwfClient::connect_local()
                .await
                .map_err(ToolError::Connect)?,
        );
        *client = Some(connected.clone());
        Ok(connected)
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
        description = "Read a task: status, metadata, blocker statuses, file path, and Markdown body.",
        annotations(read_only_hint = true)
    )]
    async fn task_get(
        &self,
        Parameters(parameters): Parameters<task_get::Parameters>,
    ) -> Result<CallToolResult, ErrorData> {
        let outcome =
            async { task_get::execute(&*self.client().await?, &self.claims, parameters).await };
        Ok(respond(outcome.await))
    }

    #[tool(
        description = "List tasks folded by group and blocker, or search their IDs, titles, and bodies when query is set.",
        annotations(read_only_hint = true)
    )]
    async fn task_find(
        &self,
        Parameters(parameters): Parameters<task_find::Parameters>,
    ) -> Result<CallToolResult, ErrorData> {
        let outcome = async { task_find::execute(&*self.client().await?, parameters).await };
        Ok(respond(outcome.await))
    }

    #[tool(description = "Create an active task with a verbatim Markdown body.")]
    async fn task_add(
        &self,
        Parameters(parameters): Parameters<task_add::Parameters>,
    ) -> Result<CallToolResult, ErrorData> {
        let outcome = async { task_add::execute(&*self.client().await?, parameters).await };
        Ok(respond(outcome.await))
    }

    #[tool(
        description = "Change task metadata or status. Edit the body in its file instead of here."
    )]
    async fn task_update(
        &self,
        Parameters(parameters): Parameters<task_update::Parameters>,
    ) -> Result<CallToolResult, ErrorData> {
        let outcome =
            async { task_update::execute(&*self.client().await?, &self.claims, parameters).await };
        Ok(respond(outcome.await))
    }

    #[tool(
        description = "Land verified tasks from their worktree: move main, close them, and remove the worktree."
    )]
    async fn task_land(
        &self,
        Parameters(parameters): Parameters<task_land::Parameters>,
    ) -> Result<CallToolResult, ErrorData> {
        let outcome = async { task_land::execute(&*self.client().await?, parameters).await };
        Ok(respond(outcome.await))
    }

    #[tool(
        description = "Claim a task while working on it so others see it running, or release it."
    )]
    async fn task_claim(
        &self,
        Parameters(parameters): Parameters<task_claim::Parameters>,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, ErrorData> {
        let claimant = self.claimant(&context);
        let outcome = tokio::select! {
            biased;
            () = context.ct.cancelled() => Err(ToolError::ClaimCancelled),
            outcome = async {
                task_claim::execute(
                    self.client().await?,
                    &self.claims,
                    claimant,
                    parameters,
                    &context,
                ).await
            } => outcome,
        };
        Ok(respond(outcome))
    }

    #[tool(
        description = "List projects, or show one project with its note paths and task groups.",
        annotations(read_only_hint = true)
    )]
    async fn project(
        &self,
        Parameters(parameters): Parameters<project::Parameters>,
    ) -> Result<CallToolResult, ErrorData> {
        let outcome = async { project::execute(&*self.client().await?, parameters).await };
        Ok(respond(outcome.await))
    }

    #[tool(description = "Create a project study note; edit its file afterwards for more content.")]
    async fn note_add(
        &self,
        Parameters(parameters): Parameters<note_add::Parameters>,
    ) -> Result<CallToolResult, ErrorData> {
        let outcome = async { note_add::execute(&*self.client().await?, parameters).await };
        Ok(respond(outcome.await))
    }
}

#[expect(
    clippy::unused_async_trait_impl,
    reason = "rmcp's tool_handler expands handler methods without awaits"
)]
#[tool_handler(router = self.tool_router)]
impl ServerHandler for Tools {
    /// Notes which dispatch a Codex call's thread belongs to before routing it: Codex's shared
    /// app-server daemon serves several threads through one MCP child, whose environment is the
    /// daemon's rather than the thread's.
    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        mut context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        let threads = session_context::codex_threads(&context.meta);
        if !threads.is_empty()
            && let Some(session) = self.codex_thread_session(threads).await
        {
            context.extensions.insert(CodexThreadSession(session));
        }
        self.tool_router
            .call(ToolCallContext::new(self, request, context))
            .await
    }

    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new("pwf", env!("CARGO_PKG_VERSION")))
            .with_instructions(INSTRUCTIONS)
    }
}
