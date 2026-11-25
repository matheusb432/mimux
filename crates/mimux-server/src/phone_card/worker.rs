use std::{ops::ControlFlow, sync::Arc, time::Duration};

use mimux_application::{
    phone_card::{
        remote_agents_hold::RemoteAgentsHold,
        send_policy::{
            self, PhoneCardDecision, PhoneCardEndDecision, PhoneCardEndReason, PhoneCardEnding,
            PhoneCardRun, PhoneCardSends,
        },
    },
    ports::{
        PHONE_CARD_START_REQUESTS, PhoneCardAttempts, PhoneCardPublishError, PhoneCardPublisher,
    },
};
use mimux_models::{
    agents::{AgentThreadHistory, AgentTime, AgentsSnapshot, RemoteHostAgentsObservation},
    phone_card::{
        PhoneCard, PhoneCardBudget, PhoneCardCalls, PhoneCardFailure, PhoneCardObservation,
        PhoneCardState,
    },
};
use tokio::{
    sync::{mpsc, oneshot, watch},
    time::Instant,
};
use tokio_util::sync::CancellationToken;

use super::PhoneCardMonitor;
use crate::demand::Interest;

/// Bounds a wait, so a clock that jumps holds no send or end back for long.
const WAIT_MAX: Duration = Duration::from_mins(1);
/// Keeps a wait that a clock's rounding cut short from being retaken at once.
const WAIT_MIN: Duration = Duration::from_millis(100);
/// Bounds one publish, its retries included.
const PUBLISH_DURATION_MAX: Duration = Duration::from_secs(15);
const SHUTDOWN_END_DURATION_MAX: Duration = Duration::from_secs(3);
/// How long the first card waits for other hosts' agents.
const HOSTS_PENDING_DURATION_MAX: Duration = Duration::from_secs(5);

pub(super) enum PhoneCardCommand {
    TurnOn(oneshot::Sender<PhoneCardState>),
    TurnOff(oneshot::Sender<PhoneCardState>),
    Read(oneshot::Sender<PhoneCardState>),
    /// Looks for the key file again, as every other command does.
    Refresh,
}

/// Every agent this machine knows, whose other hosts are observed while this is held.
pub(crate) struct FollowedAgents {
    pub(crate) snapshot: watch::Receiver<AgentsSnapshot>,
    pub(crate) history: watch::Receiver<AgentThreadHistory>,
    pub(crate) _interest: Interest,
}

pub(crate) trait PhoneCardAgents: Send + Sync + 'static {
    fn follow(&self) -> FollowedAgents;
}

impl FollowedAgents {
    /// Waits until every other host answered or failed to, or `deadline`.
    async fn hosts_answered(&mut self, deadline: Instant) {
        let answered = self.snapshot.wait_for(|snapshot| {
            snapshot
                .remote_hosts
                .iter()
                .all(|remote| remote.observation != RemoteHostAgentsObservation::Pending)
        });
        let _ = tokio::time::timeout_at(deadline, answered).await;
    }

    /// What the card's agents show at `now`, and when a held host's agents are next let go.
    fn observe(
        &mut self,
        hold: &mut RemoteAgentsHold,
        now: AgentTime,
    ) -> (PhoneCardObservation, Option<AgentTime>) {
        let mut snapshot = self.snapshot.borrow_and_update().clone();
        let released_at = hold.substitute(&mut snapshot, now);
        let history = self.history.borrow_and_update();
        (
            PhoneCardObservation::new(&snapshot, Some(&history)),
            released_at,
        )
    }

    /// Resolves true on a change, or false once nothing can change.
    async fn changed(&mut self) -> bool {
        tokio::select! {
            changed = self.snapshot.changed() => changed.is_ok(),
            changed = self.history.changed() => changed.is_ok(),
        }
    }
}

/// How a request to the publisher ended.
enum Published {
    Done,
    Failed {
        failure: PhoneCardFailure,
        /// Whether the phone may show what it asked for.
        may_have_applied: bool,
    },
    /// The server is stopping, and the request may have arrived.
    Cancelled,
}

/// Why a card stopped showing.
enum Ended {
    TurnedOff(oneshot::Sender<PhoneCardState>),
    Decided(PhoneCardEndReason),
    Failed(PhoneCardFailure),
    Cancelled,
}

/// A card to take off the phone.
struct PendingEnd {
    ending: PhoneCardEnding,
    /// The failure that stays once the card is off.
    failure_after: Option<PhoneCardFailure>,
}

pub(super) struct PhoneCardWorker<Publisher, Agents, Clock> {
    monitor: PhoneCardMonitor,
    publisher: Arc<Publisher>,
    agents: Agents,
    clock: Clock,
    commands: mpsc::Receiver<PhoneCardCommand>,
    cancellation: CancellationToken,
    sends: PhoneCardSends,
    pending_end: Option<PendingEnd>,
    /// As read when the card last turned on, less the calls since.
    budget: Option<PhoneCardBudget>,
    last_failure: Option<PhoneCardFailure>,
}

impl<Publisher, Agents, Clock> PhoneCardWorker<Publisher, Agents, Clock>
where
    Publisher: PhoneCardPublisher,
    Agents: PhoneCardAgents,
    Clock: Fn() -> AgentTime + Send + Sync + 'static,
{
    pub(super) fn new(
        monitor: PhoneCardMonitor,
        publisher: Publisher,
        agents: Agents,
        clock: Clock,
        commands: mpsc::Receiver<PhoneCardCommand>,
        cancellation: CancellationToken,
    ) -> Self {
        Self {
            monitor,
            publisher: Arc::new(publisher),
            agents,
            clock,
            commands,
            cancellation,
            sends: PhoneCardSends::default(),
            pending_end: None,
            budget: None,
            last_failure: None,
        }
    }

    pub(super) async fn run(mut self) {
        self.publish_off().await;
        loop {
            let end_due_at = self.end_if_due().await;
            let wait = end_due_at.map(|at| wait_until(at, (self.clock)()));
            let command = tokio::select! {
                biased;
                () = self.cancellation.cancelled() => break,
                command = self.commands.recv() => command,
                () = tokio::time::sleep(wait.unwrap_or_default()), if wait.is_some() => continue,
            };
            match command {
                None => break,
                Some(PhoneCardCommand::Refresh) => {
                    self.publish_off().await;
                }
                Some(PhoneCardCommand::Read(reply) | PhoneCardCommand::TurnOff(reply)) => {
                    let _ = reply.send(self.publish_off().await);
                }
                Some(PhoneCardCommand::TurnOn(reply)) => self.turn_on(reply).await,
            }
        }
        self.end_at_shutdown().await;
    }

    /// Publishes the state of a card that does not show, hidden without a key file.
    async fn publish_off(&self) -> PhoneCardState {
        let state = if self.publisher.is_configured().await {
            PhoneCardState::Off {
                last_failure: self.last_failure,
                budget: self.budget,
            }
        } else {
            PhoneCardState::Unconfigured
        };
        self.monitor.publish(state);
        state
    }

    fn publish_on(&self, run: &PhoneCardRun) -> PhoneCardState {
        let state = PhoneCardState::On {
            until: run.until(),
            budget: self.budget(),
            last_failure: self.last_failure,
        };
        self.monitor.publish(state);
        state
    }

    fn budget(&self) -> PhoneCardBudget {
        self.budget.unwrap_or(PhoneCardBudget::spent(None))
    }

    async fn turn_on(&mut self, reply: oneshot::Sender<PhoneCardState>) {
        self.last_failure = None;
        let mut agents = self.agents.follow();
        let mut hold = RemoteAgentsHold::default();
        let started = if self.publisher.is_configured().await {
            self.start(&mut agents, &mut hold).await
        } else {
            None
        };
        let Some(mut run) = started else {
            let _ = reply.send(self.publish_off().await);
            return;
        };
        tracing::info!("the phone card shows");
        let _ = reply.send(self.publish_on(&run));
        let ended = self.show(&mut run, &mut agents, &mut hold).await;
        drop(agents);
        self.end_run(&run, ended).await;
    }

    /// Takes the card off the phone after its run, answering a switch once the first attempt ended.
    async fn end_run(&mut self, run: &PhoneCardRun, ended: Ended) {
        let mut turned_off = None;
        let mut can_end = true;
        let failure_after = match ended {
            Ended::TurnedOff(reply) => {
                tracing::info!("the phone card was turned off");
                turned_off = Some(reply);
                None
            }
            Ended::Decided(reason) => {
                tracing::info!(?reason, "the phone card ended");
                self.end_failure(reason)
            }
            Ended::Failed(failure) => {
                tracing::warn!("the phone card failed");
                // Any other lasting failure refuses the end too, or leaves no card to end.
                can_end = failure == PhoneCardFailure::Rejected;
                Some(failure)
            }
            Ended::Cancelled => {
                tracing::info!("the phone card ends as the server stops");
                None
            }
        };
        if can_end {
            self.pending_end = Some(PendingEnd {
                ending: run.ending(),
                failure_after,
            });
            self.end_if_due().await;
        }
        let state = self.publish_off().await;
        if let Some(reply) = turned_off {
            let _ = reply.send(state);
        }
    }

    /// Reads the updates left and shows the first card, which replaces an end still pending. A
    /// start that failed leaves its reason.
    async fn start(
        &mut self,
        agents: &mut FollowedAgents,
        hold: &mut RemoteAgentsHold,
    ) -> Option<PhoneCardRun> {
        if let Some(refusal) = self.sends.start_refusal((self.clock)()) {
            self.last_failure = Some(refusal);
            return None;
        }
        let hosts_deadline = Instant::now() + HOSTS_PENDING_DURATION_MAX;
        let budget = self.read_usage().await?.lowered_to_counted(self.budget);
        self.budget = Some(budget);
        let Some(attempts) = send_policy::start_attempts(budget) else {
            self.last_failure = Some(quota_spent(budget));
            return None;
        };
        let cancellation = self.cancellation.clone();
        tokio::select! {
            biased;
            () = cancellation.cancelled() => return None,
            () = agents.hosts_answered(hosts_deadline) => {}
        }
        let (observed, _) = agents.observe(hold, (self.clock)());
        let card = PhoneCard::new(observed.counts);
        let publisher = Arc::clone(&self.publisher);
        let calls_max = PhoneCardCalls::new(attempts.get() * PHONE_CARD_START_REQUESTS);
        let outcome = self
            .publish(publisher.start(&card, attempts), calls_max)
            .await;
        let now = (self.clock)();
        let failure_after = match outcome {
            Published::Done => {
                self.pending_end = None;
                return Some(PhoneCardRun::new(observed, now));
            }
            Published::Failed {
                failure,
                may_have_applied,
            } => {
                self.last_failure = Some(failure);
                if !may_have_applied {
                    return None;
                }
                Some(failure)
            }
            Published::Cancelled => None,
        };
        self.pending_end = Some(PendingEnd {
            ending: PhoneCardEnding::new(now),
            failure_after,
        });
        None
    }

    async fn read_usage(&mut self) -> Option<PhoneCardBudget> {
        let publisher = Arc::clone(&self.publisher);
        let usage = tokio::select! {
            biased;
            () = self.cancellation.cancelled() => return None,
            usage = tokio::time::timeout(PUBLISH_DURATION_MAX, publisher.usage()) => usage,
        };
        match usage {
            Ok(Ok(budget)) => Some(budget),
            Ok(Err(error)) => {
                log_failure(&error);
                self.record_rate_limit(error.failure);
                self.last_failure = Some(error.failure);
                None
            }
            Err(_) => {
                self.last_failure = Some(PhoneCardFailure::Offline);
                None
            }
        }
    }

    /// Keeps the card current until it ends.
    async fn show(
        &mut self,
        run: &mut PhoneCardRun,
        agents: &mut FollowedAgents,
        hold: &mut RemoteAgentsHold,
    ) -> Ended {
        loop {
            let now = (self.clock)();
            let (observed, released_at) = agents.observe(hold, now);
            run.observe(observed, now);
            self.publish_on(run);
            let step = match send_policy::decide(run, now, self.budget(), &self.sends) {
                PhoneCardDecision::WaitUntil(at) => {
                    let at = released_at.map_or(at, |released_at| released_at.min(at));
                    self.wait(run, agents, wait_until(at, now)).await
                }
                PhoneCardDecision::Send { card, attempts } => self.send(run, &card, attempts).await,
                PhoneCardDecision::End(reason) => ControlFlow::Break(Ended::Decided(reason)),
            };
            if let ControlFlow::Break(ended) = step {
                return ended;
            }
        }
    }

    /// Waits until `wait` passed or the agents changed, answering a command that comes first.
    async fn wait(
        &mut self,
        run: &PhoneCardRun,
        agents: &mut FollowedAgents,
        wait: Duration,
    ) -> ControlFlow<Ended> {
        let command = tokio::select! {
            biased;
            () = self.cancellation.cancelled() => return ControlFlow::Break(Ended::Cancelled),
            command = self.commands.recv() => command,
            changed = agents.changed() => {
                return if changed {
                    ControlFlow::Continue(())
                } else {
                    ControlFlow::Break(Ended::Cancelled)
                };
            }
            () = tokio::time::sleep(wait) => return ControlFlow::Continue(()),
        };
        match command {
            None => ControlFlow::Break(Ended::Cancelled),
            Some(PhoneCardCommand::Refresh) => ControlFlow::Continue(()),
            Some(PhoneCardCommand::Read(reply) | PhoneCardCommand::TurnOn(reply)) => {
                let _ = reply.send(self.publish_on(run));
                ControlFlow::Continue(())
            }
            Some(PhoneCardCommand::TurnOff(reply)) => ControlFlow::Break(Ended::TurnedOff(reply)),
        }
    }

    async fn send(
        &mut self,
        run: &mut PhoneCardRun,
        card: &PhoneCard,
        attempts: PhoneCardAttempts,
    ) -> ControlFlow<Ended> {
        let publisher = Arc::clone(&self.publisher);
        let update = publisher.update(card, attempts);
        match self.publish(update, calls_max(attempts)).await {
            Published::Done => {
                self.last_failure = None;
                run.record_sent(card, (self.clock)());
                ControlFlow::Continue(())
            }
            Published::Failed { failure, .. } => {
                self.last_failure = Some(failure);
                if !failure.is_passing() {
                    return ControlFlow::Break(Ended::Failed(failure));
                }
                run.record_failure((self.clock)());
                ControlFlow::Continue(())
            }
            Published::Cancelled => ControlFlow::Break(Ended::Cancelled),
        }
    }

    /// Why a card that ended for `reason` ended early, if it did.
    fn end_failure(&self, reason: PhoneCardEndReason) -> Option<PhoneCardFailure> {
        match reason {
            PhoneCardEndReason::Expired | PhoneCardEndReason::Idle => None,
            PhoneCardEndReason::BudgetSpent => Some(quota_spent(self.budget())),
        }
    }

    /// Sends a pending end that is due, and returns when the next attempt is, if one is left.
    async fn end_if_due(&mut self) -> Option<AgentTime> {
        loop {
            let pending = self.pending_end.as_ref()?;
            let decision = pending
                .ending
                .decide((self.clock)(), self.budget(), &self.sends);
            let cancelled = match decision {
                PhoneCardEndDecision::WaitUntil(at) => return Some(at),
                PhoneCardEndDecision::Send(attempts) => self.send_end(attempts).await,
                PhoneCardEndDecision::Stale => {
                    tracing::warn!("the phone card was left to go stale");
                    self.pending_end = None;
                    false
                }
                PhoneCardEndDecision::BudgetSpent => {
                    self.last_failure = Some(quota_spent(self.budget()));
                    self.pending_end = None;
                    false
                }
            };
            if cancelled {
                return None;
            }
            self.publish_off().await;
        }
    }

    /// Sends the pending end. Returns whether the server stopped meanwhile.
    async fn send_end(&mut self, attempts: PhoneCardAttempts) -> bool {
        let publisher = Arc::clone(&self.publisher);
        let outcome = self
            .publish(publisher.end(attempts), calls_max(attempts))
            .await;
        match outcome {
            Published::Done => {
                self.last_failure = self
                    .pending_end
                    .take()
                    .and_then(|pending| pending.failure_after);
                false
            }
            Published::Failed { failure, .. } => {
                self.last_failure = Some(failure);
                if !failure.is_passing() {
                    self.pending_end = None;
                } else if let Some(pending) = &mut self.pending_end {
                    pending.ending.record_failure((self.clock)());
                }
                false
            }
            Published::Cancelled => true,
        }
    }

    /// Takes a card still on the phone off it if the publisher answers soon; it goes stale by
    /// itself otherwise.
    async fn end_at_shutdown(&mut self) {
        let Some(pending) = self.pending_end.take() else {
            return;
        };
        let decision = pending
            .ending
            .decide_last((self.clock)(), self.budget(), &self.sends);
        let PhoneCardEndDecision::Send(attempts) = decision else {
            tracing::warn!(?decision, "the phone card was left to go stale");
            return;
        };
        let ending = self.publisher.end(attempts);
        match tokio::time::timeout(SHUTDOWN_END_DURATION_MAX, ending).await {
            Ok(Ok(_)) => {}
            Ok(Err(error)) => log_failure(&error),
            Err(_) => tracing::warn!("the phone card was left to go stale"),
        }
    }

    fn record_rate_limit(&mut self, failure: PhoneCardFailure) {
        if let PhoneCardFailure::RateLimited { retry_after } = failure {
            self.sends.record_rate_limit(retry_after, (self.clock)());
        }
    }

    /// Runs one request to the publisher, recording what it may have sent: every call in
    /// `calls_max` when the request did not end.
    async fn publish(
        &mut self,
        request: impl Future<Output = Result<PhoneCardCalls, PhoneCardPublishError>> + Send,
        calls_max: PhoneCardCalls,
    ) -> Published {
        if self.cancellation.is_cancelled() {
            return Published::Cancelled;
        }
        let outcome = tokio::select! {
            biased;
            () = self.cancellation.cancelled() => None,
            outcome = tokio::time::timeout(PUBLISH_DURATION_MAX, request) => Some(outcome),
        };
        let (calls, published) = match outcome {
            None => (calls_max, Published::Cancelled),
            Some(Ok(Ok(calls))) => (calls, Published::Done),
            Some(Ok(Err(error))) => {
                log_failure(&error);
                let published = Published::Failed {
                    failure: error.failure,
                    may_have_applied: error.may_have_applied,
                };
                (error.calls, published)
            }
            Some(Err(_)) => {
                tracing::warn!("the phone card service did not answer in time");
                let published = Published::Failed {
                    failure: PhoneCardFailure::Offline,
                    may_have_applied: true,
                };
                (calls_max, published)
            }
        };
        self.budget = self.budget.map(|budget| budget.after_calls(calls));
        match published {
            Published::Failed {
                failure,
                may_have_applied,
            } => {
                if may_have_applied {
                    self.sends.record((self.clock)());
                }
                self.record_rate_limit(failure);
                if let PhoneCardFailure::QuotaSpent { resets_at } = failure {
                    let resets_at = resets_at.or(self.budget().resets_at());
                    self.budget = Some(PhoneCardBudget::spent(resets_at));
                }
            }
            Published::Done | Published::Cancelled => self.sends.record((self.clock)()),
        }
        published
    }
}

const fn calls_max(attempts: PhoneCardAttempts) -> PhoneCardCalls {
    PhoneCardCalls::new(attempts.get())
}

const fn quota_spent(budget: PhoneCardBudget) -> PhoneCardFailure {
    PhoneCardFailure::QuotaSpent {
        resets_at: budget.resets_at(),
    }
}

fn wait_until(at: AgentTime, now: AgentTime) -> Duration {
    let micros = at.unix_micros().saturating_sub(now.unix_micros());
    Duration::from_micros(u64::try_from(micros).unwrap_or(0)).clamp(WAIT_MIN, WAIT_MAX)
}

fn log_failure(error: &PhoneCardPublishError) {
    tracing::warn!(%error, "publishing the phone card failed");
}
