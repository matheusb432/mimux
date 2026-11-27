//! A publisher and agents tests drive in place of the card service and the agent monitor.

use std::{
    collections::VecDeque,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

use mimux_application::ports::{PhoneCardAttempts, PhoneCardPublishError, PhoneCardPublisher};
use mimux_models::{
    RemoteHost, RemoteHostConnection, SessionName,
    agents::{
        AgentActivity, AgentActivityRevision, AgentConversationId, AgentHarness, AgentPending,
        AgentStatus, AgentStatuses, AgentText, AgentThreadHistory, AgentThreadKey, AgentTime,
        AgentsSnapshot, RemoteHostAgents, RemoteHostAgentsObservation,
    },
    phone_card::{PhoneCard, PhoneCardBudget, PhoneCardCalls, PhoneCardCounts, PhoneCardFailure},
    terminal_activity::TerminalPaneId,
};
use tokio::sync::{mpsc, watch};

use super::{FollowedAgents, PhoneCardAgents};
use crate::demand::Demand;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Request {
    Start(PhoneCardCounts),
    Update(PhoneCardCounts),
    End,
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum Answer {
    Failed(PhoneCardFailure),
    /// Failed after an earlier attempt that may have arrived.
    FailedLater(PhoneCardFailure),
    Never,
}

/// Takes each request with as many calls as it has requests, unless told otherwise.
#[derive(Clone)]
pub(crate) struct StandInPublisher(Arc<StandInPublisherInner>);

struct StandInPublisherInner {
    configured: AtomicBool,
    usage: Mutex<Result<PhoneCardBudget, PhoneCardFailure>>,
    answers: Mutex<VecDeque<Answer>>,
    requests: mpsc::UnboundedSender<Request>,
}

impl StandInPublisher {
    pub(crate) fn new() -> (Self, mpsc::UnboundedReceiver<Request>) {
        let (requests, received) = mpsc::unbounded_channel();
        let publisher = Self(Arc::new(StandInPublisherInner {
            configured: AtomicBool::new(true),
            usage: Mutex::new(Ok(PhoneCardBudget::Unlimited)),
            answers: Mutex::default(),
            requests,
        }));
        (publisher, received)
    }

    pub(crate) fn set_configured(&self, configured: bool) {
        self.0.configured.store(configured, Ordering::SeqCst);
    }

    pub(crate) fn set_usage(&self, usage: Result<PhoneCardBudget, PhoneCardFailure>) {
        *self.0.usage.lock().unwrap() = usage;
    }

    /// Answers the next request so.
    pub(crate) fn answer_next(&self, answer: Answer) {
        self.0.answers.lock().unwrap().push_back(answer);
    }

    async fn take(
        &self,
        request: Request,
        calls: u32,
    ) -> Result<PhoneCardCalls, PhoneCardPublishError> {
        let _ = self.0.requests.send(request);
        let answer = self.0.answers.lock().unwrap().pop_front();
        match answer {
            None => Ok(PhoneCardCalls::new(calls)),
            Some(Answer::Failed(failure)) => Err(failed(failure, 1, may_have_arrived(failure))),
            Some(Answer::FailedLater(failure)) => Err(failed(failure, 2, true)),
            Some(Answer::Never) => std::future::pending().await,
        }
    }
}

const fn may_have_arrived(failure: PhoneCardFailure) -> bool {
    matches!(
        failure,
        PhoneCardFailure::Offline | PhoneCardFailure::Unavailable
    )
}

fn failed(failure: PhoneCardFailure, calls: u32, may_have_applied: bool) -> PhoneCardPublishError {
    PhoneCardPublishError {
        failure,
        calls: PhoneCardCalls::new(calls),
        may_have_applied,
        detail: anyhow::anyhow!("as the test asked"),
    }
}

impl PhoneCardPublisher for StandInPublisher {
    fn is_configured(&self) -> impl Future<Output = bool> + Send {
        std::future::ready(self.0.configured.load(Ordering::SeqCst))
    }

    fn usage(&self) -> impl Future<Output = Result<PhoneCardBudget, PhoneCardPublishError>> + Send {
        let usage = *self.0.usage.lock().unwrap();
        std::future::ready(usage.map_err(|failure| failed(failure, 0, false)))
    }

    async fn start(
        &self,
        card: &PhoneCard,
        _attempts: PhoneCardAttempts,
    ) -> Result<PhoneCardCalls, PhoneCardPublishError> {
        self.take(Request::Start(card.counts()), 2).await
    }

    async fn update(
        &self,
        card: &PhoneCard,
        _attempts: PhoneCardAttempts,
    ) -> Result<PhoneCardCalls, PhoneCardPublishError> {
        self.take(Request::Update(card.counts()), 1).await
    }

    async fn end(
        &self,
        _attempts: PhoneCardAttempts,
    ) -> Result<PhoneCardCalls, PhoneCardPublishError> {
        self.take(Request::End, 1).await
    }
}

/// Agents a test moves, observed on other hosts while someone follows them.
#[derive(Clone)]
pub(crate) struct StandInAgents {
    pub(crate) snapshot: watch::Sender<AgentsSnapshot>,
    history: watch::Sender<AgentThreadHistory>,
    pub(crate) demand: Demand,
}

impl StandInAgents {
    pub(crate) fn new(snapshot: AgentsSnapshot) -> Self {
        Self {
            snapshot: watch::Sender::new(snapshot),
            history: watch::Sender::new(AgentThreadHistory::default()),
            demand: Demand::default(),
        }
    }
}

impl PhoneCardAgents for StandInAgents {
    fn follow(&self) -> FollowedAgents {
        FollowedAgents {
            snapshot: self.snapshot.subscribe(),
            history: self.history.subscribe(),
            _interest: self.demand.register(),
        }
    }
}

pub(crate) fn agent(conversation: &str, activity: AgentActivity) -> AgentStatus {
    AgentStatus {
        thread: AgentThreadKey {
            harness: AgentHarness::ClaudeCode,
            conversation: AgentConversationId::try_new(conversation.to_owned()).unwrap(),
        },
        session: SessionName::try_new("orchard".to_owned()).unwrap(),
        pane: TerminalPaneId::new(1),
        activity,
        activity_revision: AgentActivityRevision::new(1),
        step: None,
        turn_started_at: Some(AgentTime::from_unix_micros(1)),
        activity_changed_at: AgentTime::from_unix_micros(2),
        context: None,
        tasks: Vec::new(),
        running_tool: None,
        answering: false,
        live_subagents: 0,
        live_subagent_types: Vec::new(),
        prompt_cache: None,
        context_tokens: None,
        title: None,
        claude_home: None,
        silent_since: None,
        typed_answer: None,
        retrying: false,
        turn_questions: None,
    }
}

pub(crate) fn waiting(conversation: &str) -> AgentStatus {
    let question = AgentText::from_text("Continue?").unwrap();
    agent(
        conversation,
        AgentActivity::Waiting(AgentPending::Input(question)),
    )
}

pub(crate) fn working(conversation: &str) -> AgentStatus {
    agent(conversation, AgentActivity::Working)
}

pub(crate) fn local(agents: Vec<AgentStatus>) -> AgentsSnapshot {
    AgentsSnapshot {
        local: AgentStatuses::try_new(agents).unwrap(),
        remote_hosts: Vec::new(),
    }
}

/// This machine's working agent, and another host as `observation` knows it.
pub(crate) fn with_laptop(observation: RemoteHostAgentsObservation) -> AgentsSnapshot {
    AgentsSnapshot {
        remote_hosts: vec![RemoteHostAgents {
            host: RemoteHost::try_new("laptop".to_owned()).unwrap(),
            observation,
            connection: RemoteHostConnection::default(),
        }],
        ..local(vec![working("here")])
    }
}

pub(crate) fn observed(agents: Vec<AgentStatus>) -> RemoteHostAgentsObservation {
    RemoteHostAgentsObservation::Observed(AgentStatuses::try_new(agents).unwrap())
}
