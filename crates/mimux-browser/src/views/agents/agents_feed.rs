//! Follows every agent the server knows, on this computer and its configured hosts, while the page
//! is visible: in detail while a screen shows them, and otherwise only their summary.

use std::rc::Rc;

use futures_util::future::{AbortHandle, Abortable};
use gloo_timers::future::TimeoutFuture;
use leptos::{prelude::*, task::spawn_local};
use mimux_client::MimuxClient;
use mimux_models::{
    HostSession, RemoteHost,
    agents::{
        AgentThreadHistory, AgentsSnapshot, AgentsSummary, SessionMark,
        thread_zones::AgentThreadCounts,
    },
};
use mimux_wire::pb::{WatchAgentsRequest, WatchAgentsResponse, stream_open};

use crate::shared::{
    error::log_warning,
    foreground::{ForegroundContext, ForegroundGeneration, now_ms},
    grpc::RequestError,
    streaming::{Updates, reconnect_backoff::ReconnectBackoff},
    wire_contract::use_wire_contract_check,
};

const STREAM_RECONNECT_DELAY_INITIAL_MS: u32 = 250;
/// A server without agents closes their stream at once, so reopening backs off this far.
const STREAM_RECONNECT_DELAY_MAX_MS: u32 = 30_000;

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) enum AgentsFeed {
    #[default]
    Loading,
    Known {
        snapshot: AgentsSnapshot,
        history: Option<AgentThreadHistory>,
    },
    /// Only what counts agents and marks sessions, while no screen shows their details.
    Summarized(AgentsSummary),
    /// The server offers no agents, or their stream failed; the agents are unknown.
    Unavailable,
}

impl AgentsFeed {
    /// The summary of the known agents; `None` while they are loading or unavailable.
    fn summary(&self) -> Option<AgentsSummary> {
        match self {
            Self::Known { snapshot, history } => {
                Some(AgentsSummary::new(snapshot, history.as_ref()))
            }
            Self::Summarized(summary) => Some(summary.clone()),
            Self::Loading | Self::Unavailable => None,
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct AgentsContext {
    feed: RwSignal<AgentsFeed>,
    summary: Memo<Option<AgentsSummary>>,
    counts: Memo<Option<AgentThreadCounts>>,
    /// How many mounted screens show each agent's details.
    detail_screens: RwSignal<usize>,
}

impl AgentsContext {
    pub(crate) fn feed(self) -> ReadSignal<AgentsFeed> {
        self.feed.read_only()
    }

    /// Follows every agent's details while the calling component lives, instead of the summary.
    pub(crate) fn show_details(self) {
        self.detail_screens.update(|screens| *screens += 1);
        on_cleanup(move || {
            self.detail_screens
                .try_update(|screens| *screens = screens.saturating_sub(1));
        });
    }

    /// The counts of the known agents; `None` while they are loading or unavailable.
    pub(crate) fn counts(self) -> Option<AgentThreadCounts> {
        self.counts.get()
    }

    pub(crate) fn needs_owner(self) -> bool {
        self.counts().is_some_and(|counts| counts.needs_owner > 0)
    }

    /// Why `host`'s agents are unknown, while they are.
    pub(crate) fn host_unreachable_reason(self, host: &RemoteHost) -> Option<String> {
        self.summary.with(|summary| {
            summary
                .as_ref()?
                .unreachable_reason(host)
                .map(ToOwned::to_owned)
        })
    }

    /// The mark of `session`, whose attention is `attention_pending`; while agents are unknown the
    /// session counts as running none.
    pub(crate) fn session_mark(
        self,
        session: &HostSession,
        attention_pending: bool,
    ) -> Option<SessionMark> {
        self.feed.with(|feed| match feed {
            AgentsFeed::Known { snapshot, .. } => {
                SessionMark::new(snapshot.session_agents(session), attention_pending)
            }
            AgentsFeed::Summarized(summary) => {
                SessionMark::from_states(summary.session_states(session), attention_pending)
            }
            AgentsFeed::Loading | AgentsFeed::Unavailable => {
                SessionMark::new([], attention_pending)
            }
        })
    }
}

/// What the agents stream sends: each agent's details, as changes after a first snapshot, or
/// their summary.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum AgentsDetail {
    Details,
    Summary,
}

impl AgentsDetail {
    const fn request(self) -> WatchAgentsRequest {
        WatchAgentsRequest {
            local_only: false,
            changes: true,
            summary: matches!(self, Self::Summary),
            sync: None,
            threads: matches!(self, Self::Details),
        }
    }
}

pub(crate) fn provide_agents_feed() {
    let grpc_client = expect_context::<MimuxClient>();
    let foreground = expect_context::<ForegroundContext>();
    let request_wire_contract_check = use_wire_contract_check();
    let feed = RwSignal::new(AgentsFeed::Loading);
    let summary = Memo::new(move |_| feed.with(AgentsFeed::summary));
    let counts =
        Memo::new(move |_| summary.with(|summary| summary.as_ref().map(AgentsSummary::counts)));
    let detail_screens = RwSignal::new(0_usize);
    provide_context(AgentsContext {
        feed,
        summary,
        counts,
        detail_screens,
    });
    let detail = Memo::new(move |_| {
        if detail_screens.get() > 0 {
            AgentsDetail::Details
        } else {
            AgentsDetail::Summary
        }
    });
    let abort_handle = RwSignal::<Option<AbortHandle>, LocalStorage>::new_local(None);
    Effect::new(
        move |previous: Option<(Option<ForegroundGeneration>, AgentsDetail)>| {
            let generation = foreground.is_visible().then(|| foreground.generation());
            let detail = detail.get();
            if previous == Some((generation, detail)) {
                return (generation, detail);
            }
            abort_stream(abort_handle);
            // Agents change while the page is hidden, so what it showed is no longer known; a
            // screen that only asks for more detail keeps the summary until the details arrive.
            if previous.is_none_or(|(previous, _)| previous != generation) {
                feed.set(AgentsFeed::Loading);
            }
            if generation.is_some() {
                let (handle, registration) = AbortHandle::new_pair();
                abort_handle.set(Some(handle));
                let stream = AgentsStream {
                    grpc_client: grpc_client.clone(),
                    feed,
                    detail,
                    request_wire_contract_check: Rc::clone(&request_wire_contract_check),
                };
                spawn_local(async move {
                    let _ = Abortable::new(stream.follow(), registration).await;
                });
            }
            (generation, detail)
        },
    );
    on_cleanup(move || abort_stream(abort_handle));
}

fn abort_stream(abort_handle: RwSignal<Option<AbortHandle>, LocalStorage>) {
    abort_handle.update(|handle| {
        if let Some(handle) = handle.take() {
            handle.abort();
        }
    });
}

/// One stream's subscription, reopened with backoff until its owner aborts it.
struct AgentsStream {
    grpc_client: MimuxClient,
    feed: RwSignal<AgentsFeed>,
    detail: AgentsDetail,
    /// Asks whether the server was updated when a frame cannot be decoded, so a stale page
    /// reloads instead of retrying forever.
    request_wire_contract_check: Rc<dyn Fn()>,
}

impl AgentsStream {
    async fn follow(self) {
        let mut backoff = ReconnectBackoff::new(
            STREAM_RECONNECT_DELAY_INITIAL_MS,
            STREAM_RECONNECT_DELAY_MAX_MS,
        );
        loop {
            let updates = Updates::<WatchAgentsResponse>::open(
                self.grpc_client.clone(),
                stream_open::Request::Agents(self.detail.request()),
            )
            .await;
            let open_ms = match updates {
                Ok(updates) => {
                    let opened_at = now_ms();
                    self.consume(updates).await;
                    Some(now_ms().saturating_sub(opened_at))
                }
                Err(error) => {
                    self.check_contract_after(&error);
                    log_warning("opening agents stream failed", RequestError::from(error));
                    self.feed.set(AgentsFeed::Unavailable);
                    None
                }
            };
            TimeoutFuture::new(backoff.delay_after(open_ms)).await;
        }
    }

    async fn consume(&self, mut updates: Updates<WatchAgentsResponse>) {
        loop {
            let response = match updates.message().await {
                Ok(Some(response)) => response,
                Ok(None) => break,
                Err(error) => {
                    self.check_contract_after(&error);
                    log_warning("agents stream failed", RequestError::from(error));
                    break;
                }
            };
            match self.feed.with_untracked(|feed| receive(feed, response)) {
                Ok(next) => self.feed.set(next),
                Err(error) => {
                    (self.request_wire_contract_check)();
                    log_warning("decoding agents failed", error);
                    break;
                }
            }
        }
        self.feed.set(AgentsFeed::Loading);
    }

    fn check_contract_after(&self, error: &tonic::Status) {
        if error.code() == tonic::Code::DataLoss {
            (self.request_wire_contract_check)();
        }
    }
}

/// The feed after `response`, given the feed earlier responses of the same stream built.
fn receive(
    feed: &AgentsFeed,
    mut response: WatchAgentsResponse,
) -> Result<AgentsFeed, mimux_wire::DecodeModelError> {
    if let Some(summary) = response.summary {
        return AgentsSummary::try_from(summary).map(AgentsFeed::Summarized);
    }
    let followed = match feed {
        AgentsFeed::Known { snapshot, .. } => Some(snapshot),
        AgentsFeed::Loading | AgentsFeed::Summarized(_) | AgentsFeed::Unavailable => None,
    };
    let history = match response.threads.take() {
        Some(history) => Some(AgentThreadHistory::try_from(history)?),
        None if response.changes => match feed {
            AgentsFeed::Known { history, .. } => history.clone(),
            _ => None,
        },
        None => None,
    };
    let snapshot = mimux_wire::agents::follow_agents(followed, response)?;
    Ok(AgentsFeed::Known { snapshot, history })
}

#[cfg(test)]
mod tests {
    use mimux_models::agents::{AgentStatuses, AgentsSnapshotChanges};

    use super::*;

    #[test]
    fn a_summary_replaces_details_and_changes_need_the_details_they_change() {
        let snapshot = AgentsSnapshot::default();
        let summary = AgentsSummary::new(&snapshot, None);
        assert_eq!(
            receive(
                &AgentsFeed::Known {
                    snapshot: snapshot.clone(),
                    history: None
                },
                WatchAgentsResponse::from(&summary)
            ),
            Ok(AgentsFeed::Summarized(summary.clone()))
        );
        let changes = WatchAgentsResponse::from(&AgentsSnapshotChanges::default());
        assert!(receive(&AgentsFeed::Summarized(summary), changes.clone()).is_err());
        assert_eq!(
            receive(
                &AgentsFeed::Known {
                    snapshot: snapshot.clone(),
                    history: None
                },
                changes
            ),
            Ok(AgentsFeed::Known {
                snapshot: snapshot.clone(),
                history: None
            })
        );
        assert_eq!(
            receive(&AgentsFeed::Loading, WatchAgentsResponse::from(&snapshot)),
            Ok(AgentsFeed::Known {
                snapshot: AgentsSnapshot {
                    local: AgentStatuses::default(),
                    remote_hosts: Vec::new(),
                },
                history: None
            })
        );
    }

    #[test]
    fn thread_updates_preserve_agents_and_agent_deltas_preserve_history() {
        let snapshot = AgentsSnapshot::default();
        let history = AgentThreadHistory::default();
        let start = receive(&AgentsFeed::Loading, WatchAgentsResponse::from(&snapshot)).unwrap();
        let next = receive(
            &start,
            WatchAgentsResponse {
                changes: true,
                threads: Some((&history).into()),
                ..WatchAgentsResponse::default()
            },
        )
        .unwrap();
        assert_eq!(
            next,
            AgentsFeed::Known {
                snapshot: snapshot.clone(),
                history: Some(history)
            }
        );
        assert_eq!(
            receive(
                &next,
                WatchAgentsResponse::from(&AgentsSnapshotChanges::default())
            )
            .unwrap(),
            next
        );
        assert_eq!(
            receive(&next, WatchAgentsResponse::from(&snapshot)).unwrap(),
            start
        );
    }

    #[test]
    fn counts_group_agents_as_the_agents_screen_does() {
        use mimux_models::{
            SessionName,
            agents::{AgentSummary, AgentSummaryState},
        };

        let agents = [
            AgentSummaryState::Working,
            AgentSummaryState::Delegating,
            AgentSummaryState::Done,
            AgentSummaryState::Waiting,
            AgentSummaryState::Failed,
        ]
        .map(|state| AgentSummary {
            host: None,
            session: SessionName::try_new("atlas".to_owned()).unwrap(),
            state,
        });
        let summary = AgentsSummary::try_new(agents.to_vec(), Vec::new(), None).unwrap();
        assert_eq!(
            summary.counts(),
            AgentThreadCounts {
                needs_owner: 2,
                working: 2,
                to_review: 1,
            }
        );
    }
}
