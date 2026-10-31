//! This machine's Claude Code and Codex agents, folded from their hooks' reports, and the
//! configured hosts' agents, observed through their own Mimux.

use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use mimux_application::{
    agents::answer_agent::AgentAnswerLedger,
    ports::{
        AgentInputClient, TaskTracker as _, terminal_activity_client::TerminalActivityClient as _,
    },
};
use mimux_infra::{pwf::PwfTasks, ssh::SshRemoteHosts, tmux::Tmux};
use mimux_models::{
    HostSession, RemoteHost,
    agents::{
        AgentActivity, AgentActivityRevision, AgentAnswer, AgentAnswerError, AgentConversationId,
        AgentEvent, AgentHarness, AgentInput, AgentInputTarget, AgentPaneObservation,
        AgentRegistry, AgentReportOutcome, AgentStatuses, AgentTaskId, AgentTaskSummary, AgentText,
        AgentTime, AgentsSnapshot, RemoteHostAgents, RemoteHostAgentsObservation,
    },
    terminal_activity::{TerminalAttentionReason, TerminalForeground, TerminalPaneId},
};
use mimux_wire::agents::AgentReportRequest;
use tokio::sync::{Notify, mpsc, watch};
use tokio_util::sync::CancellationToken;

mod remote_hosts;

/// Rescans panes while agents run, so closed panes and exited agents expire.
const PANE_SCAN_INTERVAL: Duration = Duration::from_secs(5);
/// Refreshes linked tasks while agents run, besides each prompt's refresh.
const TASK_REFRESH_INTERVAL: Duration = Duration::from_mins(2);

/// Attention an agent raises on its session, which the terminal activity monitor applies.
#[derive(Clone, Debug)]
pub(crate) struct AgentAttention {
    pub(crate) session: HostSession,
    pub(crate) reason: TerminalAttentionReason,
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum AgentReportError {
    #[error("agents report only from the default tmux server")]
    OtherTmuxServer,
    #[error("this platform reports no agents")]
    Unsupported,
}

struct AgentState {
    registry: AgentRegistry,
    remote_hosts: Vec<RemoteHostAgents>,
    /// Agents that started needing their owner before an inspection named their session.
    attention_pending: HashSet<AgentConversationId>,
}

struct AgentMonitorInner {
    state: Mutex<AgentState>,
    snapshot: watch::Sender<AgentsSnapshot>,
    local: watch::Sender<AgentStatuses>,
    panes_stale: Notify,
    tasks_stale: Notify,
    tmux: Option<Tmux>,
    tmux_socket: Option<PathBuf>,
    pwf: PwfTasks,
    hosts: Arc<[RemoteHost]>,
    ssh: SshRemoteHosts,
    attention: Option<mpsc::Sender<AgentAttention>>,
    /// Admits one answer at a time, so two answers cannot both take one revision.
    answers: tokio::sync::Mutex<()>,
}

/// Types into this machine's agent panes; without tmux there are no agents to answer.
pub(crate) struct AgentTerminal(Option<Tmux>);

impl AgentInputClient for AgentTerminal {
    async fn send_agent_input(
        &self,
        pane: TerminalPaneId,
        input: AgentInput,
    ) -> anyhow::Result<()> {
        match &self.0 {
            Some(tmux) => tmux.send_agent_input(pane, input).await,
            None => anyhow::bail!("this machine runs no agents"),
        }
    }
}

/// Reports, answers, and publishes agents; [`AgentMonitor::run`] keeps them current.
#[derive(Clone)]
pub(crate) struct AgentMonitor(Arc<AgentMonitorInner>);

fn now() -> AgentTime {
    let micros = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| {
            i64::try_from(elapsed.as_micros()).unwrap_or(i64::MAX)
        });
    AgentTime::from_unix_micros(micros)
}

impl AgentMonitor {
    pub(crate) fn new(
        tmux: Option<Tmux>,
        hosts: Vec<RemoteHost>,
        ssh: SshRemoteHosts,
        pwf: PwfTasks,
        attention: Option<mpsc::Sender<AgentAttention>>,
    ) -> Self {
        #[cfg(unix)]
        let tmux_socket = tmux
            .as_ref()
            .map(|_| mimux_infra::tmux::default_server_socket_path());
        #[cfg(not(unix))]
        let tmux_socket = None;
        let remote_hosts: Vec<_> = hosts
            .iter()
            .map(|host| RemoteHostAgents {
                host: host.clone(),
                observation: RemoteHostAgentsObservation::Pending,
            })
            .collect();
        let snapshot = AgentsSnapshot {
            local: AgentStatuses::default(),
            remote_hosts: remote_hosts.clone(),
        };
        Self(Arc::new(AgentMonitorInner {
            state: Mutex::new(AgentState {
                registry: AgentRegistry::default(),
                remote_hosts,
                attention_pending: HashSet::new(),
            }),
            snapshot: watch::Sender::new(snapshot),
            local: watch::Sender::new(AgentStatuses::default()),
            panes_stale: Notify::new(),
            tasks_stale: Notify::new(),
            tmux,
            tmux_socket,
            pwf,
            hosts: hosts.into(),
            ssh,
            attention,
            answers: tokio::sync::Mutex::new(()),
        }))
    }

    /// Holds answers to this machine's agents back until the guard drops.
    pub(crate) async fn admit_answer(&self) -> tokio::sync::MutexGuard<'_, ()> {
        self.0.answers.lock().await
    }

    pub(crate) fn terminal(&self) -> AgentTerminal {
        AgentTerminal(self.0.tmux.clone())
    }

    pub(crate) fn tasks(&self) -> &PwfTasks {
        &self.0.pwf
    }

    fn lock(&self) -> MutexGuard<'_, AgentState> {
        self.0.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Publishes the current agents to watchers whose view changed.
    fn publish(&self, state: &AgentState) {
        let local = state.registry.statuses();
        self.0.local.send_if_modified(|previous| {
            let changed = *previous != local;
            if changed {
                previous.clone_from(&local);
            }
            changed
        });
        let snapshot = AgentsSnapshot {
            local,
            remote_hosts: state.remote_hosts.clone(),
        };
        self.0.snapshot.send_if_modified(|previous| {
            let changed = *previous != snapshot;
            if changed {
                *previous = snapshot;
            }
            changed
        });
    }

    pub(crate) fn subscribe(&self) -> watch::Receiver<AgentsSnapshot> {
        self.0.snapshot.subscribe()
    }

    pub(crate) fn subscribe_local(&self) -> watch::Receiver<AgentStatuses> {
        self.0.local.subscribe()
    }

    pub(crate) fn report(&self, request: AgentReportRequest) -> Result<(), AgentReportError> {
        let Some(socket) = &self.0.tmux_socket else {
            return Err(AgentReportError::Unsupported);
        };
        if Path::new(&request.tmux_socket_path) != socket {
            return Err(AgentReportError::OtherTmuxServer);
        }
        let conversation = request.report.conversation.clone();
        let prompted = matches!(request.report.event, AgentEvent::PromptSubmitted);
        let mut state = self.lock();
        let tasks_before = state.registry.task_ids();
        let outcome = state.registry.apply(request.report);
        if !outcome.changed() {
            return Ok(());
        }
        if state.registry.has_unresolved_panes() {
            self.0.panes_stale.notify_one();
        }
        if prompted || state.registry.task_ids() != tasks_before {
            self.0.tasks_stale.notify_one();
        }
        if outcome == AgentReportOutcome::RaisesAttention
            && !self.raise_attention(&state, &conversation)
        {
            state.attention_pending.insert(conversation);
        }
        self.publish(&state);
        Ok(())
    }

    /// Raises the agent's attention on its session, unless its session is not named yet.
    fn raise_attention(&self, state: &AgentState, conversation: &AgentConversationId) -> bool {
        let Some(session) = state.registry.session_of(conversation) else {
            return false;
        };
        if let Some(agent) = state
            .registry
            .statuses()
            .as_slice()
            .iter()
            .find(|agent| &agent.conversation == conversation)
        {
            self.send_attention(
                HostSession::local(session.clone()),
                &agent.activity,
                agent.harness,
            );
        }
        true
    }

    fn send_attention(
        &self,
        session: HostSession,
        activity: &AgentActivity,
        harness: AgentHarness,
    ) {
        let (Some(attention), Some(notice)) =
            (&self.0.attention, activity.attention_notice(harness))
        else {
            return;
        };
        let _ = attention.try_send(AgentAttention {
            session,
            reason: TerminalAttentionReason::Notification(notice),
        });
    }

    /// Keeps panes, linked tasks, and other hosts' agents current until cancelled.
    pub(crate) async fn run(self, cancellation: CancellationToken) {
        let observers = self
            .0
            .hosts
            .iter()
            .map(|host| remote_hosts::observe(&self, host.clone()));
        // Without configured hosts the observers finish at once; the other loops still run.
        let observing = async {
            futures_util::future::join_all(observers).await;
            std::future::pending::<()>().await;
        };
        tokio::select! {
            () = cancellation.cancelled() => {}
            () = self.scan_panes() => {}
            () = self.refresh_tasks() => {}
            () = observing => {}
        }
    }

    async fn scan_panes(&self) {
        let Some(tmux) = &self.0.tmux else {
            return std::future::pending().await;
        };
        let mut interval = tokio::time::interval(PANE_SCAN_INTERVAL);
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tokio::select! {
                () = self.0.panes_stale.notified() => {}
                _ = interval.tick() => {
                    if self.lock().registry.is_empty() { continue; }
                }
            }
            let panes = match tmux.inspect_panes().await {
                Ok(panes) => panes,
                Err(error) => {
                    tracing::debug!(%error, "inspecting panes for agents failed");
                    continue;
                }
            };
            let panes: Vec<_> = panes
                .into_iter()
                .map(|pane| AgentPaneObservation {
                    pane: pane.pane_id,
                    session: pane.session_name,
                    foreground: TerminalForeground::from_process_name(
                        &pane.foreground_process_name,
                    ),
                })
                .collect();
            let mut state = self.lock();
            if state.registry.observe_panes(&panes) {
                self.raise_pending_attention(&mut state);
                self.publish(&state);
            }
        }
    }

    /// Raises the attention of agents whose sessions an inspection named since they started
    /// needing their owner, and forgets agents that are gone.
    fn raise_pending_attention(&self, state: &mut AgentState) {
        let pending = std::mem::take(&mut state.attention_pending);
        state.attention_pending = pending
            .into_iter()
            .filter(|conversation| {
                state.registry.contains(conversation) && !self.raise_attention(state, conversation)
            })
            .collect();
    }

    async fn refresh_tasks(&self) {
        let mut interval = tokio::time::interval(TASK_REFRESH_INTERVAL);
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tokio::select! {
                () = self.0.tasks_stale.notified() => {}
                _ = interval.tick() => {}
            }
            let ids = self.lock().registry.task_ids();
            for id in ids {
                self.refresh_task(id).await;
            }
        }
    }

    async fn refresh_task(&self, id: AgentTaskId) {
        let Some(summary) = self.task_summary(&id).await else {
            return;
        };
        let mut state = self.lock();
        if state.registry.set_task_summary(id, summary) {
            self.publish(&state);
        }
    }

    /// What pwf knows of a linked task, or `None` when pwf cannot answer.
    async fn task_summary(&self, id: &AgentTaskId) -> Option<Option<AgentTaskSummary>> {
        match self.0.pwf.task(id).await {
            Ok(task) => Some(task.and_then(|task| {
                Some(AgentTaskSummary {
                    title: AgentText::from_text(&task.title)?,
                    status: AgentText::from_text(&task.status)?,
                })
            })),
            Err(error) => {
                tracing::debug!(%id, error = format!("{error:#}"), "resolving a linked task failed");
                None
            }
        }
    }

    fn record_remote(&self, host: &RemoteHost, observation: RemoteHostAgentsObservation) {
        let mut state = self.lock();
        let Some(remote) = state
            .remote_hosts
            .iter_mut()
            .find(|remote| &remote.host == host)
        else {
            return;
        };
        if remote.observation == observation {
            return;
        }
        if let (
            RemoteHostAgentsObservation::Observed(previous),
            RemoteHostAgentsObservation::Observed(current),
        ) = (&remote.observation, &observation)
        {
            self.follow_remote_attention(host, previous, current);
        }
        remote.observation = observation;
        self.publish(&state);
    }
}

impl AgentMonitor {
    /// The host raises its agents' attention on its own sessions; this machine's tabs of those
    /// sessions follow it.
    fn follow_remote_attention(
        &self,
        host: &RemoteHost,
        previous: &AgentStatuses,
        current: &AgentStatuses,
    ) {
        for agent in current.as_slice() {
            let raised = previous
                .as_slice()
                .iter()
                .find(|known| known.conversation == agent.conversation)
                .is_some_and(|known| agent.raised_attention_since(known));
            if raised {
                self.send_attention(
                    HostSession::remote(host.clone(), agent.session.clone()),
                    &agent.activity,
                    agent.harness,
                );
            }
        }
    }
}

impl AgentAnswerLedger for AgentMonitor {
    fn answer_input(
        &self,
        conversation: &AgentConversationId,
        revision: AgentActivityRevision,
        answer: &AgentAnswer,
    ) -> Result<AgentInputTarget, AgentAnswerError> {
        self.lock()
            .registry
            .answer_input(conversation, revision, answer)
    }

    fn record_answer(
        &self,
        conversation: &AgentConversationId,
        revision: AgentActivityRevision,
        answer: &AgentAnswer,
    ) {
        let mut state = self.lock();
        if state
            .registry
            .record_answer(conversation, revision, answer, now())
            .changed()
        {
            self.publish(&state);
        }
    }
}
