//! This machine's Claude Code and Codex agents, folded from their hooks' reports, and the
//! configured hosts' agents, observed through their own Mimux.

use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use mimux_application::{
    agents::{answer_agent::AgentAnswerLedger, resume_agent_thread::ResumableAgentThreads},
    ports::{AgentInputClient, TaskTracker as _},
};
use mimux_infra::{agent_processes::AgentHomes, agent_turn_questions::ClaudeTurnQuestionDetector};
use mimux_models::{
    HostSession, RemoteHost, RemoteHostConnection, SessionName,
    agents::{
        AgentActivityRevision, AgentAnswer, AgentAnswerError, AgentDialogScreen, AgentEvent,
        AgentHostSync, AgentInput, AgentInputTarget, AgentPaneObservation, AgentRegistry,
        AgentReport, AgentReportOutcome, AgentResumeCommand, AgentStatuses, AgentTaskId,
        AgentTaskSummary, AgentText, AgentThreadAdoption, AgentThreadHistory, AgentThreadKey,
        AgentTime, AgentsSnapshot, RemoteHostAgents, RemoteHostAgentsObservation,
        codex_action_required,
    },
    terminal_activity::{
        TerminalAttentionReason, TerminalForeground, TerminalNotification, TerminalPaneId,
    },
};
use mimux_wire::agents::AgentReportRequest;
use tokio::sync::{Notify, mpsc, watch};
use tokio_util::sync::CancellationToken;

use crate::{
    demand::{Demand, Interest},
    demo::SampleAgentTerminal,
    mux::{LocalPanes, PaneServer},
    remote_hosts::{RemoteHosts, observation_time},
};

mod deadlines;
mod persistence;
mod reconciliation;
mod remote_hosts;
mod report_spool;
mod thread_sync;
mod threads;
mod turn_questions;

pub(crate) use persistence::AgentThreadsStore;
pub(crate) use turn_questions::configured_turn_question_detector;

/// Rescans panes and agents' processes while agents run, so closed panes and exited agents
/// expire.
const PANE_SCAN_INTERVAL: Duration = Duration::from_secs(5);
/// Refreshes linked tasks while agents run, besides each prompt's refresh.
const TASK_REFRESH_INTERVAL: Duration = Duration::from_mins(2);
/// Holds a resumed thread back from another resume this long, while its agent starts and its
/// first report makes it live.
const RESUME_CLAIM_DURATION: Duration = Duration::from_mins(1);

/// Attention an agent raises on its session, which the terminal activity monitor applies.
#[derive(Clone, Debug)]
pub(crate) struct AgentAttention {
    pub(crate) session: HostSession,
    pub(crate) reason: TerminalAttentionReason,
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum AgentReportError {
    #[error("agents report only from a pane of the multiplexer this server drives")]
    OtherServer,
    #[error("this lifecycle or platform reports no agents")]
    Unsupported,
}

struct AgentState {
    registry: AgentRegistry,
    remote_hosts: Vec<RemoteHostAgents>,
    /// How this host replicates each configured host's threads, in configuration order.
    peer_syncs: Vec<(RemoteHost, AgentHostSync)>,
    /// Agents whose attention is due once a scan publishes their session.
    attention_pending: HashSet<AgentThreadKey>,
    /// Threads resumed recently, when each resume claimed them; one per thread.
    resuming: HashMap<AgentThreadKey, Instant>,
}

struct AgentMonitorInner {
    state: Mutex<AgentState>,
    snapshot: watch::Sender<AgentsSnapshot>,
    local: watch::Sender<AgentStatuses>,
    panes_stale: Notify,
    tasks_stale: Notify,
    /// Wakes the deadline follower after a change that may move the registry's next deadline.
    deadlines_stale: Notify,
    panes: Option<LocalPanes>,
    /// The server of `panes`, which reports must come from.
    pane_server: Option<PaneServer>,
    pwf: crate::tasks_module::ModuleTaskTracker,
    remote_hosts: RemoteHosts,
    /// Streams that follow every agent, for which other hosts' observers follow their live
    /// agents besides their rows.
    remote_demand: Demand,
    /// Moves when a client asks every observer to reconnect now.
    sync_requests: watch::Sender<()>,
    /// The threads clients list beside the live agents.
    history: watch::Sender<AgentThreadHistory>,
    /// Wakes the history's reread after a merge or a peer's replication changed.
    history_stale: Notify,
    attention: Option<mpsc::Sender<AgentAttention>>,
    /// Admits one answer at a time, so two answers cannot both take one revision.
    answers: tokio::sync::Mutex<()>,
    /// Stores the threads behind the registry; without it they live only in memory.
    writer: Option<persistence::AgentThreadsWriter>,
    /// Where `mimux agents report` spools the reports this server could not take.
    report_spool: Option<PathBuf>,
    /// Where the harnesses record the processes that run threads, besides their reported homes.
    homes: AgentHomes,
    /// Detects the questions in finished turns' final messages; absent while it is off.
    turn_questions: Option<turn_questions::TurnQuestionDetection>,
}

/// Where answers to this machine's agents are typed.
pub(crate) enum AgentTerminal {
    Panes(LocalPanes),
    Sample(SampleAgentTerminal),
    /// Without a multiplexer there are no agents to answer.
    Absent,
}

impl AgentInputClient for AgentTerminal {
    async fn send_agent_input(
        &self,
        pane: TerminalPaneId,
        input: AgentInput,
    ) -> anyhow::Result<()> {
        match self {
            Self::Panes(panes) => panes.send_agent_input(pane, input).await,
            Self::Sample(terminal) => terminal.send_agent_input(pane, input).await,
            Self::Absent => anyhow::bail!("this machine runs no agents"),
        }
    }

    async fn read_agent_screen(&self, pane: TerminalPaneId) -> anyhow::Result<AgentDialogScreen> {
        match self {
            Self::Panes(panes) => panes.read_agent_screen(pane).await,
            Self::Sample(terminal) => terminal.read_agent_screen(pane).await,
            Self::Absent => anyhow::bail!("this machine runs no agents"),
        }
    }

    async fn send_resume_command(
        &self,
        session: &SessionName,
        command: &AgentResumeCommand,
    ) -> anyhow::Result<()> {
        match self {
            Self::Panes(panes) => panes.send_resume_command(session, command).await,
            Self::Sample(terminal) => terminal.send_resume_command(session, command).await,
            Self::Absent => anyhow::bail!("this machine runs no multiplexer to resume agents in"),
        }
    }
}

/// Reports, answers, and publishes agents; [`AgentMonitor::run`] keeps them current.
#[derive(Clone)]
pub(crate) struct AgentMonitor(Arc<AgentMonitorInner>, Option<SampleAgentTerminal>);

pub(crate) fn now() -> AgentTime {
    let micros = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| {
            i64::try_from(elapsed.as_micros()).unwrap_or(i64::MAX)
        });
    AgentTime::from_unix_micros(micros)
}

impl AgentMonitor {
    /// Restores the threads `store` holds, which it then keeps current, checks their
    /// processes through the records `homes` keep, and detects the questions of finished turns
    /// through `turn_question_detector`.
    pub(crate) fn new(
        panes: Option<LocalPanes>,
        hosts: RemoteHosts,
        pwf: crate::tasks_module::ModuleTaskTracker,
        attention: Option<mpsc::Sender<AgentAttention>>,
        store: Option<AgentThreadsStore>,
        homes: AgentHomes,
        turn_question_detector: Option<ClaudeTurnQuestionDetector>,
    ) -> Self {
        let pane_server = panes.as_ref().and_then(LocalPanes::server);
        let remote_hosts: Vec<_> = hosts
            .configured()
            .iter()
            .map(|host| RemoteHostAgents {
                host: host.clone(),
                observation: RemoteHostAgentsObservation::Pending,
                connection: RemoteHostConnection::default(),
            })
            .collect();
        let peer_syncs = hosts
            .configured()
            .iter()
            .map(|host| (host.clone(), AgentHostSync::Pending))
            .collect();
        let mut registry = AgentRegistry::default();
        let (writer, report_spool) = store
            .map(|store| {
                for thread in store.restored {
                    registry.restore(thread);
                }
                let writer = persistence::AgentThreadsWriter::new(store.db, store.identity);
                // A restored thread ends one that reported earlier from its pane, which the
                // first drain stores.
                writer.mark_dirty();
                (writer, store.report_spool)
            })
            .unzip();
        let local = registry.statuses();
        let snapshot = AgentsSnapshot {
            local: local.clone(),
            remote_hosts: remote_hosts.clone(),
        };
        let inner = AgentMonitorInner {
            state: Mutex::new(AgentState {
                registry,
                remote_hosts,
                peer_syncs,
                attention_pending: HashSet::new(),
                resuming: HashMap::new(),
            }),
            snapshot: watch::Sender::new(snapshot),
            local: watch::Sender::new(local),
            panes_stale: Notify::new(),
            tasks_stale: Notify::new(),
            deadlines_stale: Notify::new(),
            panes,
            pane_server,
            pwf,
            remote_hosts: hosts,
            remote_demand: Demand::default(),
            sync_requests: watch::Sender::new(()),
            history: watch::Sender::new(AgentThreadHistory::default()),
            history_stale: Notify::new(),
            attention,
            answers: tokio::sync::Mutex::new(()),
            writer,
            report_spool,
            homes,
            turn_questions: turn_question_detector.map(turn_questions::TurnQuestionDetection::new),
        };
        Self(Arc::new(inner), None)
    }

    /// Answers the demo's sample agents, which run in no pane, through `terminal`.
    pub(crate) fn with_sample_terminal(self, terminal: Option<SampleAgentTerminal>) -> Self {
        Self(self.0, terminal)
    }

    /// Holds answers to this machine's agents back until the guard drops.
    pub(crate) async fn admit_answer(&self) -> tokio::sync::MutexGuard<'_, ()> {
        self.0.answers.lock().await
    }

    pub(crate) fn terminal(&self) -> AgentTerminal {
        match (&self.0.panes, &self.1) {
            (Some(panes), _) => AgentTerminal::Panes(panes.clone()),
            (None, Some(terminal)) => AgentTerminal::Sample(terminal.clone()),
            (None, None) => AgentTerminal::Absent,
        }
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

    /// Follows every agent, and observes other hosts' agents until the returned interest drops.
    pub(crate) fn subscribe(&self) -> (watch::Receiver<AgentsSnapshot>, Interest) {
        (self.0.snapshot.subscribe(), self.0.remote_demand.register())
    }

    pub(crate) fn subscribe_local(&self) -> watch::Receiver<AgentStatuses> {
        self.0.local.subscribe()
    }

    /// Applies a report from a pane of the multiplexer this server drives, and refuses one that
    /// names none.
    pub(crate) async fn report(&self, request: AgentReportRequest) -> Result<(), AgentReportError> {
        let Some(server) = &self.0.pane_server else {
            return Err(AgentReportError::Unsupported);
        };
        let pane = server
            .report_pane(&request.pane)
            .ok_or(AgentReportError::OtherServer)?;
        self.accept_report(request.with_pane(pane)).await;
        Ok(())
    }

    /// Applies a report from a pane of this machine's multiplexer. A report whose event can
    /// register a thread the registry does not hold takes the thread up from its stored row;
    /// any other report for such a thread changes nothing, so it reads no row.
    async fn accept_report(&self, report: AgentReport) {
        let adopts = report.event.registers() && !self.lock().registry.knows(&report.thread);
        match &self.0.writer {
            Some(writer) if adopts => self.report_adopting(writer, report).await,
            _ => self.apply_report(report, AgentThreadAdoption::Fresh),
        }
    }

    fn apply_report(&self, report: AgentReport, adoption: AgentThreadAdoption) {
        let thread = report.thread.clone();
        let prompted = matches!(report.event, AgentEvent::PromptSubmitted);
        let turn_message = match &report.event {
            AgentEvent::TurnStopped {
                message: Some(message),
                ..
            } if self.0.turn_questions.is_some() => Some(message.clone()),
            _ => None,
        };
        let mut state = self.lock();
        let tasks_before = state.registry.task_ids();
        let outcome = state.registry.apply_adopting(report, adoption, now());
        if !outcome.changed() {
            return;
        }
        if state.registry.contains(&thread) {
            state.resuming.remove(&thread);
        }
        self.mark_dirty();
        self.0.deadlines_stale.notify_one();
        if state.registry.has_unresolved_panes() {
            self.0.panes_stale.notify_one();
        }
        if prompted || state.registry.task_ids() != tasks_before {
            self.0.tasks_stale.notify_one();
        }
        if let (Some(detection), Some(message), Some(revision)) = (
            &self.0.turn_questions,
            turn_message,
            state.registry.answered_turn(&thread),
        ) {
            detection.request(thread.clone(), revision, message);
        }
        // The push gate reads whether the agent waits from the published agents.
        self.publish(&state);
        if outcome == AgentReportOutcome::RaisesAttention && !self.raise_attention(&state, &thread)
        {
            state.attention_pending.insert(thread);
        }
    }

    /// Wakes the writer after a registry mutation that may have changed a thread durably.
    fn mark_dirty(&self) {
        if let Some(writer) = &self.0.writer {
            writer.mark_dirty();
        }
    }

    /// Raises the agent's attention on its session, unless its session is not named yet.
    fn raise_attention(&self, state: &AgentState, thread: &AgentThreadKey) -> bool {
        let Some(session) = state.registry.session_of(thread) else {
            return false;
        };
        if let Some(agent) = state
            .registry
            .statuses()
            .as_slice()
            .iter()
            .find(|agent| &agent.thread == thread)
        {
            self.send_attention(
                HostSession::local(session.clone()),
                agent.attention_notice(),
            );
        }
        true
    }

    fn send_attention(&self, session: HostSession, notice: Option<TerminalNotification>) {
        let (Some(attention), Some(notice)) = (&self.0.attention, notice) else {
            return;
        };
        let _ = attention.try_send(AgentAttention {
            session,
            reason: TerminalAttentionReason::Notification(notice),
        });
    }

    /// Keeps panes, linked tasks, other hosts' agents and threads, and the thread history
    /// current, and stores threads as they change, until cancelled; then stores what changed
    /// last.
    pub(crate) async fn run(self, cancellation: CancellationToken) {
        let observers = self
            .0
            .remote_hosts
            .configured()
            .iter()
            .map(|host| remote_hosts::observe(&self, host.clone()));
        // Without configured hosts the observers finish at once; the other loops still run.
        let observing = async {
            futures_util::future::join_all(observers).await;
            std::future::pending::<()>().await;
        };
        let following = async {
            tokio::select! {
                () = cancellation.cancelled() => {}
                () = self.scan_panes() => {}
                () = self.refresh_tasks() => {}
                () = self.refresh_history() => {}
                () = self.follow_deadlines() => {}
                () = self.detect_turn_questions() => {}
                () = observing => {}
            }
        };
        // The writer stops only between batches, so a batch it drained is never dropped.
        tokio::join!(following, self.write_behind(&cancellation));
    }

    /// Inspects panes, and checks the live threads' processes, while agents run and whenever a
    /// report leaves a pane unnamed.
    async fn scan_panes(&self) {
        let Some(local_panes) = &self.0.panes else {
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
            let Some(panes) = inspect_panes(local_panes).await else {
                continue;
            };
            let checked_at = now();
            let processes = self.thread_processes().await;
            let mut state = self.lock();
            let AgentState {
                registry,
                attention_pending,
                ..
            } = &mut *state;
            let panes_changed = registry.observe_panes_with_attention(&panes, now(), |thread| {
                attention_pending.insert(thread.clone());
            });
            let processes_changed = state.registry.end_gone_processes(&processes, checked_at);
            if panes_changed || processes_changed {
                self.mark_dirty();
                self.publish(&state);
                self.raise_pending_attention(&mut state);
            }
        }
    }

    /// Raises the attention of agents whose sessions an inspection named since they started
    /// needing their owner, and forgets agents that are gone.
    fn raise_pending_attention(&self, state: &mut AgentState) {
        let pending = std::mem::take(&mut state.attention_pending);
        state.attention_pending = pending
            .into_iter()
            .filter(|thread| {
                state.registry.contains(thread) && !self.raise_attention(state, thread)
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
        let connection_previous = remote.connection;
        let recovered = matches!(observation, RemoteHostAgentsObservation::Observed(_))
            && !matches!(remote.observation, RemoteHostAgentsObservation::Observed(_));
        match &observation {
            RemoteHostAgentsObservation::Observed(_) => {
                remote.connection.observe_success(observation_time());
            }
            RemoteHostAgentsObservation::Unreachable(_) => {
                remote.connection.observe_failure(observation_time());
            }
            RemoteHostAgentsObservation::Pending => {}
        }
        if remote.observation == observation
            && !remote.connection.differs_visibly_from(connection_previous)
        {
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
        if recovered {
            self.0.remote_hosts.request_listing();
        }
    }
}

/// The panes of this machine's multiplexer, or `None` when it cannot tell.
async fn inspect_panes(local_panes: &LocalPanes) -> Option<Vec<AgentPaneObservation>> {
    let panes = match local_panes.inspect_panes().await {
        Ok(panes) => panes,
        Err(error) => {
            tracing::debug!(%error, "inspecting panes for agents failed");
            return None;
        }
    };
    Some(
        panes
            .into_iter()
            .map(|pane| AgentPaneObservation {
                pane: pane.pane_id,
                session: pane.session_name,
                foreground: TerminalForeground::from_process_name(&pane.foreground_process_name),
                codex_action_required: codex_action_required(&pane.title),
            })
            .collect(),
    )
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
                .find(|known| known.thread == agent.thread)
                .is_some_and(|known| agent.raised_attention_since(known));
            if raised {
                self.send_attention(
                    HostSession::remote(host.clone(), agent.session.clone()),
                    agent.attention_notice(),
                );
            }
        }
    }
}

impl ResumableAgentThreads for AgentMonitor {
    fn claim_resume(&self, thread: &AgentThreadKey) -> bool {
        let mut state = self.lock();
        let now = Instant::now();
        state
            .resuming
            .retain(|_, claimed_at| now.duration_since(*claimed_at) < RESUME_CLAIM_DURATION);
        if state.registry.contains(thread) || state.resuming.contains_key(thread) {
            return false;
        }
        state.resuming.insert(thread.clone(), now);
        true
    }

    fn release_resume(&self, thread: &AgentThreadKey) {
        self.lock().resuming.remove(thread);
    }
}

impl AgentAnswerLedger for AgentMonitor {
    fn answer_input(
        &self,
        thread: &AgentThreadKey,
        revision: AgentActivityRevision,
        answer: &AgentAnswer,
    ) -> Result<AgentInputTarget, AgentAnswerError> {
        self.lock().registry.answer_input(thread, revision, answer)
    }

    fn confirm_dialog_shown(
        &self,
        thread: &AgentThreadKey,
        revision: AgentActivityRevision,
        screen: &AgentDialogScreen,
    ) -> Result<(), AgentAnswerError> {
        let mut state = self.lock();
        let confirmed = state
            .registry
            .confirm_dialog_shown(thread, revision, screen, now());
        let moved = state
            .registry
            .version_of(thread)
            .is_some_and(|version| version.activity_revision != revision);
        if moved {
            self.mark_dirty();
            self.0.deadlines_stale.notify_one();
            self.publish(&state);
        }
        confirmed
    }

    fn record_answer(
        &self,
        thread: &AgentThreadKey,
        revision: AgentActivityRevision,
        answer: &AgentAnswer,
    ) {
        let mut state = self.lock();
        if state
            .registry
            .record_answer(thread, revision, answer, now())
            .changed()
        {
            self.mark_dirty();
            self.0.deadlines_stale.notify_one();
            self.publish(&state);
        }
    }

    async fn moved_past(
        &self,
        thread: &AgentThreadKey,
        revision: AgentActivityRevision,
        wait: Duration,
    ) -> bool {
        let changes = self.0.local.subscribe();
        let moved = || {
            self.lock()
                .registry
                .version_of(thread)
                .is_none_or(|version| version.activity_revision != revision)
        };
        tokio::time::timeout(wait, holds_after_changes(changes, moved))
            .await
            .unwrap_or(false)
    }
}

/// Resolves true once `holds` does, checking it again after each change `changes` sees, or false
/// once its sender is gone.
async fn holds_after_changes<T>(mut changes: watch::Receiver<T>, holds: impl Fn() -> bool) -> bool {
    while !holds() {
        if changes.changed().await.is_err() {
            return false;
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use mimux_models::agents::{
        AgentConversationId, AgentHarness, AgentSessionEndReason, AgentSessionStartSource,
        AgentTaskIds,
    };

    use super::*;

    #[test]
    fn resumed_thread_can_resume_again_after_reporting_live_and_exiting() {
        let monitor = AgentMonitor::new(
            None,
            RemoteHosts::new(Vec::new(), mimux_infra::ssh::SshRemoteHosts::default()),
            crate::tasks_module::ModuleTaskTracker::default(),
            None,
            None,
            AgentHomes::default(),
            None,
        );
        let thread = AgentThreadKey {
            harness: AgentHarness::ClaudeCode,
            conversation: AgentConversationId::try_new("resumed-thread".to_owned()).unwrap(),
        };
        let report = |at, event| AgentReport {
            thread: thread.clone(),
            pane: TerminalPaneId::new(1),
            observed_at: AgentTime::from_unix_micros(at),
            tasks: AgentTaskIds::default(),
            claude_home: None,
            working_directory: None,
            event,
        };

        assert!(monitor.claim_resume(&thread));
        assert!(!monitor.claim_resume(&thread));
        monitor.apply_report(
            report(1, AgentEvent::SessionEnded(AgentSessionEndReason::Other)),
            AgentThreadAdoption::Fresh,
        );
        assert!(!monitor.claim_resume(&thread));
        monitor.apply_report(
            report(
                2,
                AgentEvent::SessionStarted(AgentSessionStartSource::Other),
            ),
            AgentThreadAdoption::Fresh,
        );
        assert!(!monitor.claim_resume(&thread));
        monitor.apply_report(
            report(3, AgentEvent::SessionEnded(AgentSessionEndReason::Other)),
            AgentThreadAdoption::Fresh,
        );
        assert!(monitor.claim_resume(&thread));
        assert!(!monitor.claim_resume(&thread));
    }
}
