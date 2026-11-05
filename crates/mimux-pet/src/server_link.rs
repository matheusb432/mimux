//! Follows the local Mimux server's agents, Claude usage, and projects for one pet process, on a
//! thread of its own, and answers agents through it. Each process that shows sessions or usage
//! keeps its own link; the desk, the dashboard, the answer panel, and the settings window share
//! nothing but the server.

pub mod projects;
pub mod sessions;

use std::{
    sync::{Arc, Mutex, PoisonError},
    thread,
    time::{Duration, Instant},
};

use anyhow::Context as _;
use mimux_client::{
    MimuxClient, host_request, local_server, request,
    streaming::{ClientStream, StreamConnection},
};
use mimux_models::{
    agents::AgentsSnapshot, claude_usage::ClaudeUsageSnapshot, connections::ConfiguredServerPort,
};
use mimux_wire::{agents::AgentAnswerRequest, pb};
use projects::ProjectCatalog;
use tokio::sync::{Notify, mpsc, oneshot};

const RECONNECT_DELAY_MIN: Duration = Duration::from_millis(500);
const RECONNECT_DELAY_MAX: Duration = Duration::from_secs(5);
const ANSWER_QUEUE_LENGTH_MAX: usize = 4;
/// Bounds listing the projects, which holds up the link's other streams while it waits.
const PROJECTS_LIST_DURATION_MAX: Duration = Duration::from_secs(5);
/// How long a failed listing waits before the link lists the projects again.
const PROJECTS_RETRY_DELAY: Duration = Duration::from_secs(5);

/// Whether the link holds.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub enum ServerReach {
    /// Before the first connection finishes.
    #[default]
    Connecting,
    Reached,
    Lost(LostServer),
}

/// Why the link has no server, and when it tries again.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LostServer {
    pub reason: LostReason,
    /// The transport or gRPC error.
    pub cause: String,
    pub retry_at: Instant,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LostReason {
    /// Nothing answers on the port, or the connection broke.
    Down,
    /// A server of the previous version answers but streams no Claude usage.
    Outdated,
}

/// A server that answers without the usage stream the pet follows.
#[derive(Debug, thiserror::Error)]
#[error("the server streams no Claude usage; update Mimux")]
struct ServerOutdated;

/// What the link last learned. `generation` advances with each change, so a reader redraws
/// only when it moved.
#[derive(Clone, Debug, Default)]
pub struct LinkState {
    pub reach: ServerReach,
    pub agents: AgentsSnapshot,
    /// `None` until the server's first usage snapshot.
    pub usage: Option<ClaudeUsageSnapshot>,
    /// Empty until the server first lists its projects.
    pub projects: ProjectCatalog,
    /// The port of the server the link last reached.
    pub port: Option<ConfiguredServerPort>,
    pub generation: u64,
}

struct AnswerJob {
    request: AgentAnswerRequest,
    reply: oneshot::Sender<Result<(), String>>,
}

/// A pending answer's outcome: the server's reason when it refused or could not deliver it.
pub struct AnswerReply(oneshot::Receiver<Result<(), String>>);

impl AnswerReply {
    /// The outcome once it is known, without waiting.
    pub fn try_take(&mut self) -> Option<Result<(), String>> {
        match self.0.try_recv() {
            Ok(outcome) => Some(outcome),
            Err(oneshot::error::TryRecvError::Empty) => None,
            Err(oneshot::error::TryRecvError::Closed) => {
                Some(Err("the server link stopped".to_owned()))
            }
        }
    }
}

/// One process's link; dropping it stops the thread at its next wake.
pub struct ServerLink {
    state: Arc<Mutex<LinkState>>,
    answers: mpsc::Sender<AnswerJob>,
    retry: Arc<Notify>,
}

impl ServerLink {
    pub fn start() -> anyhow::Result<Self> {
        let state = Arc::new(Mutex::new(LinkState::default()));
        let (answers, jobs) = mpsc::channel(ANSWER_QUEUE_LENGTH_MAX);
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .context("could not start the server link's runtime")?;
        let retry = Arc::new(Notify::new());
        let shared = Arc::clone(&state);
        let retry_signal = Arc::clone(&retry);
        thread::Builder::new()
            .name("server-link".into())
            .spawn(move || runtime.block_on(follow(&shared, jobs, &retry_signal)))
            .context("could not start the server link")?;
        Ok(Self {
            state,
            answers,
            retry,
        })
    }

    /// Ends the wait before the next attempt on a lost server.
    pub fn retry_now(&self) {
        self.retry.notify_one();
    }

    /// The latest state, cloned so the caller holds no lock while it draws.
    pub fn state(&self) -> LinkState {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    pub fn generation(&self) -> u64 {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .generation
    }

    /// Sends `request` to the server; the reply arrives once it typed the answer or refused it.
    pub fn answer(&self, request: AgentAnswerRequest) -> AnswerReply {
        let (reply, outcome) = oneshot::channel();
        if let Err(error) = self.answers.try_send(AnswerJob { request, reply }) {
            let job = match error {
                mpsc::error::TrySendError::Full(job) | mpsc::error::TrySendError::Closed(job) => {
                    job
                }
            };
            let _ = job
                .reply
                .send(Err("another answer is still on its way".to_owned()));
        }
        AnswerReply(outcome)
    }
}

fn update(state: &Mutex<LinkState>, change: impl FnOnce(&mut LinkState)) {
    let mut state = state.lock().unwrap_or_else(PoisonError::into_inner);
    change(&mut state);
    state.generation = state.generation.wrapping_add(1);
}

/// Follows the server until the link is dropped, reconnecting with backoff.
async fn follow(state: &Mutex<LinkState>, mut jobs: mpsc::Receiver<AnswerJob>, retry: &Notify) {
    let mut delay = RECONNECT_DELAY_MIN;
    loop {
        let error = match connect_and_follow(state, &mut jobs, &mut delay).await {
            Ok(Stopped) => return,
            Err(error) => error,
        };
        let reason = if error.is::<ServerOutdated>() {
            LostReason::Outdated
        } else {
            LostReason::Down
        };
        let lost = LostServer {
            reason,
            cause: format!("{error:#}"),
            retry_at: Instant::now() + delay,
        };
        update(state, |state| {
            state.reach = ServerReach::Lost(lost);
            state.agents = AgentsSnapshot::default();
            state.usage = None;
            state.projects = ProjectCatalog::default();
        });
        let waited = tokio::select! {
            () = tokio::time::sleep(delay) => true,
            () = retry.notified() => true,
            job = jobs.recv() => match job {
                Some(job) => {
                    let _ = job.reply.send(Err("Mimux's server is not running".to_owned()));
                    true
                }
                None => false,
            },
        };
        if !waited {
            return;
        }
        delay = (delay * 2).min(RECONNECT_DELAY_MAX);
    }
}

/// The link was dropped.
struct Stopped;

/// A server the link connected to.
struct Connected {
    client: MimuxClient,
    connection: StreamConnection,
    port: ConfiguredServerPort,
}

/// Finds the port as mimux-gui does, rereading the configuration on each attempt.
async fn connect() -> anyhow::Result<Connected> {
    let configuration = local_server::configuration_path()?;
    let document = local_server::read_configuration(&configuration)?;
    let port = local_server::resolve_port(
        None,
        std::env::var("MIMUX_PORT").ok().as_deref(),
        local_server::configured_port(&document, &configuration)?,
    )?;
    let client = local_server::connect(port).await?;
    let bootstrap = client
        .connections()
        .open_stream_connection(request(pb::OpenStreamConnectionRequest {}))
        .await
        .map_err(mimux_client::RpcError::from)?
        .into_inner();
    let connection =
        StreamConnection::connect(bootstrap, &format!("http://127.0.0.1:{port}")).await?;
    Ok(Connected {
        client,
        connection,
        port,
    })
}

async fn connect_and_follow(
    state: &Mutex<LinkState>,
    jobs: &mut mpsc::Receiver<AnswerJob>,
    delay: &mut Duration,
) -> anyhow::Result<Stopped> {
    let connected = connect().await?;
    let result = follow_streams(state, &connected, jobs, delay).await;
    connected.connection.close().await;
    result
}

async fn follow_streams(
    state: &Mutex<LinkState>,
    Connected {
        client,
        connection,
        port,
    }: &Connected,
    jobs: &mut mpsc::Receiver<AnswerJob>,
    delay: &mut Duration,
) -> anyhow::Result<Stopped> {
    let mut agents: ClientStream = connection
        .open(pb::stream_open::Request::Agents(pb::WatchAgentsRequest {
            local_only: false,
            changes: true,
            summary: false,
            sync: None,
            threads: false,
        }))
        .await?;
    let mut usage: ClientStream = connection
        .open(pb::stream_open::Request::Usage(pb::WatchUsageRequest {}))
        .await?;
    // A server of the previous version streams agents but closes a usage stream it does not know,
    // so only both first snapshots reach it.
    let (first_agents, first_usage) = tokio::try_join!(
        agents.message::<pb::WatchAgentsResponse>(),
        usage.message::<pb::WatchUsageResponse>(),
    )?;
    let first_agents =
        AgentsSnapshot::try_from(first_agents.context("the server stopped streaming agents")?)?;
    let first_usage = ClaudeUsageSnapshot::try_from(first_usage.ok_or(ServerOutdated)?)?;
    *delay = RECONNECT_DELAY_MIN;
    update(state, |state| {
        state.reach = ServerReach::Reached;
        state.agents = first_agents;
        state.usage = Some(first_usage);
        state.port = Some(*port);
    });
    // Claiming no revisions has the first change name every catalog, so the projects are listed
    // once the stream opens.
    let mut catalog_changes: ClientStream = connection
        .open(pb::stream_open::Request::CatalogChanges(
            pb::WatchCatalogChangesRequest::default(),
        ))
        .await?;
    let mut projects_retry_at: Option<tokio::time::Instant> = None;
    loop {
        tokio::select! {
            message = agents.message::<pb::WatchAgentsResponse>() => {
                let response = message?.context("the server stopped streaming agents")?;
                let snapshot = {
                    let state = state.lock().unwrap_or_else(PoisonError::into_inner);
                    mimux_wire::agents::follow_agents(Some(&state.agents), response)?
                };
                update(state, |state| state.agents = snapshot);
            }
            message = usage.message::<pb::WatchUsageResponse>() => {
                let snapshot = ClaudeUsageSnapshot::try_from(
                    message?.context("the server stopped streaming Claude usage")?,
                )?;
                update(state, |state| state.usage = Some(snapshot));
            }
            message = catalog_changes.message::<pb::WatchCatalogChangesResponse>() => {
                let changes =
                    message?.context("the server stopped streaming catalog changes")?;
                if changes.projects {
                    projects_retry_at = list_projects(state, client).await;
                }
            }
            () = sleep_until(projects_retry_at), if projects_retry_at.is_some() => {
                projects_retry_at = list_projects(state, client).await;
            }
            job = jobs.recv() => {
                let Some(job) = job else {
                    return Ok(Stopped);
                };
                let client = client.clone();
                tokio::spawn(async move {
                    let _ = job.reply.send(answer(&client, &job.request).await);
                });
            }
        }
    }
}

/// Reads the server's projects into `state`; a failed listing keeps the last one and returns when
/// to list them again.
async fn list_projects(
    state: &Mutex<LinkState>,
    client: &MimuxClient,
) -> Option<tokio::time::Instant> {
    let mut projects = client.projects();
    let listed = projects.list_projects(request(pb::ListProjectsRequest {}));
    let failure = match tokio::time::timeout(PROJECTS_LIST_DURATION_MAX, listed).await {
        Ok(Ok(response)) => {
            let catalog = ProjectCatalog::from_listing(response.into_inner().projects);
            update(state, |state| state.projects = catalog);
            return None;
        }
        Ok(Err(status)) => status.message().to_owned(),
        Err(_) => "the server did not list them in time".to_owned(),
    };
    eprintln!("could not list Mimux's projects: {failure}");
    Some(tokio::time::Instant::now() + PROJECTS_RETRY_DELAY)
}

/// Waits until `deadline`, or forever without one.
async fn sleep_until(deadline: Option<tokio::time::Instant>) {
    match deadline {
        Some(deadline) => tokio::time::sleep_until(deadline).await,
        None => std::future::pending().await,
    }
}

/// Answers within the request's deadline, which leaves another host's answer longer.
async fn answer(client: &MimuxClient, answer: &AgentAnswerRequest) -> Result<(), String> {
    client
        .agents()
        .answer_agent(host_request(pb::AnswerAgentRequest::from(answer)))
        .await
        .map(drop)
        .map_err(|status| status.message().to_owned())
}
