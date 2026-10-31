//! Follows every agent the server knows, on this computer and its configured hosts, while the page
//! is visible.

use futures_util::future::{AbortHandle, Abortable};
use gloo_timers::future::TimeoutFuture;
use leptos::{prelude::*, task::spawn_local};
use mimux_client::MimuxClient;
use mimux_models::{
    HostSession,
    agents::{AgentsOverview, AgentsSnapshot, SessionMark},
};
use mimux_wire::pb::{WatchAgentsRequest, WatchAgentsResponse, stream_open};

use crate::shared::{
    error::log_warning,
    foreground::{ForegroundContext, ForegroundGeneration},
    grpc::RequestError,
    streaming::Updates,
};

const STREAM_RECONNECT_DELAY_INITIAL_MS: u32 = 250;
/// A server without agents closes their stream at once, so reopening backs off this far.
const STREAM_RECONNECT_DELAY_MAX_MS: u32 = 30_000;

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) enum AgentsFeed {
    #[default]
    Loading,
    Known(AgentsSnapshot),
    /// The server offers no agents, or their stream failed; the agents are unknown.
    Unavailable,
}

/// How many known agents need their owner, are working, and are done.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) struct AgentCounts {
    pub(crate) needs_owner: usize,
    pub(crate) working: usize,
    pub(crate) done: usize,
}

impl AgentCounts {
    fn new(snapshot: &AgentsSnapshot) -> Self {
        let overview = AgentsOverview::new(snapshot);
        Self {
            needs_owner: overview.needs_owner.len(),
            working: overview.working.len(),
            done: overview.done.len(),
        }
    }

    pub(crate) const fn total(self) -> usize {
        self.needs_owner + self.working + self.done
    }
}

#[derive(Clone, Copy)]
pub(crate) struct AgentsContext {
    feed: RwSignal<AgentsFeed>,
    counts: Memo<Option<AgentCounts>>,
}

impl AgentsContext {
    pub(crate) fn feed(self) -> ReadSignal<AgentsFeed> {
        self.feed.read_only()
    }

    /// The counts of the known agents; `None` while they are loading or unavailable.
    pub(crate) fn counts(self) -> Option<AgentCounts> {
        self.counts.get()
    }

    pub(crate) fn needs_owner(self) -> bool {
        self.counts().is_some_and(|counts| counts.needs_owner > 0)
    }

    /// The mark of `session`, whose attention is `attention_pending`; while agents are unknown the
    /// session counts as running none.
    pub(crate) fn session_mark(
        self,
        session: &HostSession,
        attention_pending: bool,
    ) -> Option<SessionMark> {
        self.feed.with(|feed| match feed {
            AgentsFeed::Known(snapshot) => {
                SessionMark::new(snapshot.session_agents(session), attention_pending)
            }
            AgentsFeed::Loading | AgentsFeed::Unavailable => {
                SessionMark::new([], attention_pending)
            }
        })
    }
}

pub(crate) fn provide_agents_feed() {
    let grpc_client = expect_context::<MimuxClient>();
    let foreground = expect_context::<ForegroundContext>();
    let feed = RwSignal::new(AgentsFeed::Loading);
    let counts = Memo::new(move |_| {
        feed.with(|feed| match feed {
            AgentsFeed::Known(snapshot) => Some(AgentCounts::new(snapshot)),
            AgentsFeed::Loading | AgentsFeed::Unavailable => None,
        })
    });
    provide_context(AgentsContext { feed, counts });
    let abort_handle = RwSignal::<Option<AbortHandle>, LocalStorage>::new_local(None);
    Effect::new(move |previous: Option<Option<ForegroundGeneration>>| {
        let generation = foreground.is_visible().then(|| foreground.generation());
        if previous == Some(generation) {
            return generation;
        }
        abort_stream(abort_handle);
        // Agents change while the page is hidden, so what it showed is no longer known.
        feed.set(AgentsFeed::Loading);
        if generation.is_some() {
            let (handle, registration) = AbortHandle::new_pair();
            abort_handle.set(Some(handle));
            let grpc_client = grpc_client.clone();
            spawn_local(async move {
                let _ = Abortable::new(follow_agents(grpc_client, feed), registration).await;
            });
        }
        generation
    });
    on_cleanup(move || abort_stream(abort_handle));
}

fn abort_stream(abort_handle: RwSignal<Option<AbortHandle>, LocalStorage>) {
    abort_handle.update(|handle| {
        if let Some(handle) = handle.take() {
            handle.abort();
        }
    });
}

async fn follow_agents(grpc_client: MimuxClient, feed: RwSignal<AgentsFeed>) {
    let mut reconnect_delay_ms = STREAM_RECONNECT_DELAY_INITIAL_MS;
    loop {
        let updates = Updates::<WatchAgentsResponse>::open(
            grpc_client.clone(),
            stream_open::Request::Agents(WatchAgentsRequest { local_only: false }),
        )
        .await;
        match updates {
            Ok(updates) => {
                reconnect_delay_ms = STREAM_RECONNECT_DELAY_INITIAL_MS;
                consume_agents(updates, feed).await;
            }
            Err(error) => {
                log_warning("opening agents stream failed", RequestError::from(error));
                feed.set(AgentsFeed::Unavailable);
            }
        }
        TimeoutFuture::new(reconnect_delay_ms).await;
        reconnect_delay_ms = reconnect_delay_ms
            .saturating_mul(2)
            .min(STREAM_RECONNECT_DELAY_MAX_MS);
    }
}

async fn consume_agents(mut updates: Updates<WatchAgentsResponse>, feed: RwSignal<AgentsFeed>) {
    loop {
        match updates.message().await {
            Ok(Some(response)) => match AgentsSnapshot::try_from(response) {
                Ok(snapshot) => feed.set(AgentsFeed::Known(snapshot)),
                Err(error) => {
                    log_warning("decoding agents failed", error);
                    break;
                }
            },
            Ok(None) => break,
            Err(error) => {
                log_warning("agents stream failed", RequestError::from(error));
                break;
            }
        }
    }
    feed.set(AgentsFeed::Loading);
}
