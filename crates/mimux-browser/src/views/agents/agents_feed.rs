//! Follows every agent the server knows, on this computer and its configured hosts, while the page
//! is visible: in detail while a screen shows them, and otherwise only their summary.

use leptos::prelude::*;
use mimux_client::MimuxClient;
use mimux_models::{
    GatewayMachine, HostSession, MachineName, RemoteHost,
    agents::{
        AgentThreadHistory, AgentsSnapshot, AgentsSummary, SessionMark,
        thread_zones::AgentThreadCounts,
    },
};
use mimux_wire::pb::{WatchAgentsRequest, WatchAgentsResponse, stream_open};

use crate::shared::{
    snapshot_store::{SnapshotStore, snapshot_format::SnapshotEntryName},
    streaming::{
        FeedUpdate,
        held_feed::{FeedReceipt, HeldFeed},
        visible_feed::{
            FollowChange, StreamAttemptEnd, UndecodableUpdate, VisibleFeed,
            follow_while_visible_with,
        },
    },
};

const AGENTS_SNAPSHOT: SnapshotEntryName = SnapshotEntryName::new("agents.workspace");
/// The agents a per-origin snapshot kept, which name its box's own agents with no host.
const LEGACY_AGENTS_SNAPSHOT: SnapshotEntryName = SnapshotEntryName::new("agents");

/// The agents with the box that reported them, so their sessions keep naming their machine.
#[derive(Clone, PartialEq, prost::Message)]
struct SavedAgents {
    #[prost(string, optional, tag = "1")]
    machine: Option<String>,
    #[prost(message, optional, tag = "2")]
    response: Option<WatchAgentsResponse>,
}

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
    /// Whether the feed holds agents, which a new stream refreshes rather than replaces with
    /// a loading state.
    const fn is_known(&self) -> bool {
        matches!(self, Self::Known { .. } | Self::Summarized(_))
    }

    /// The feed as one stream response, which [`receive`] reads back.
    fn to_response(&self) -> Option<WatchAgentsResponse> {
        match self {
            Self::Known { snapshot, history } => {
                let mut response = WatchAgentsResponse::from(snapshot);
                response.threads = history.as_ref().map(Into::into);
                Some(response)
            }
            Self::Summarized(summary) => Some(WatchAgentsResponse::from(summary)),
            Self::Loading | Self::Unavailable => None,
        }
    }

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
    /// The box the feed's agents came from, which names its own agents with no host.
    gateway: RwSignal<GatewayMachine>,
    summary: Memo<Option<AgentsSummary>>,
    counts: Memo<Option<AgentThreadCounts>>,
    /// How many mounted screens show each agent's details.
    detail_screens: RwSignal<usize>,
}

impl AgentsContext {
    pub(crate) fn feed(self) -> ReadSignal<AgentsFeed> {
        self.feed.read_only()
    }

    /// The box whose own agents the feed names with no host.
    pub(crate) fn gateway_untracked(self) -> GatewayMachine {
        self.gateway.get_untracked()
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
        let session = &self
            .gateway
            .with(|gateway| gateway.relative_session(session));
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
    /// The request, which names the summary the feed holds when it asks for summaries.
    fn request(self, held_summary: HeldFeed, client: &MimuxClient) -> WatchAgentsRequest {
        WatchAgentsRequest {
            held_summary_fingerprint: match self {
                Self::Summary => held_summary.request(client),
                Self::Details => None,
            },
            local_only: false,
            changes: true,
            summary: matches!(self, Self::Summary),
            sync: None,
            threads: matches!(self, Self::Details),
        }
    }
}

pub(crate) fn provide_agents_feed() {
    let snapshot = expect_context::<SnapshotStore>();
    let saved = snapshot
        .restore::<SavedAgents>(AGENTS_SNAPSHOT)
        .and_then(|saved| {
            let machine = saved.machine.map(MachineName::try_new).transpose().ok()?;
            Some((GatewayMachine::new(machine), saved.response?))
        })
        .or_else(|| {
            let response = snapshot
                .restore_legacy::<WatchAgentsResponse>(LEGACY_AGENTS_SNAPSHOT, AGENTS_SNAPSHOT)?;
            Some((snapshot.legacy_machine(), response))
        })
        .and_then(|(machine, response)| {
            Some((machine, receive(&AgentsFeed::Loading, response).ok()?))
        });
    let (saved_gateway, saved) = saved.unzip();
    let feed = RwSignal::new(saved.unwrap_or_default());
    let gateway = RwSignal::new(saved_gateway.unwrap_or_default());
    snapshot.follow(
        AGENTS_SNAPSHOT,
        move || feed.track(),
        move || {
            let response = feed.try_with_untracked(AgentsFeed::to_response).flatten()?;
            Some(SavedAgents {
                machine: gateway
                    .try_with_untracked(|gateway| gateway.name().map(ToString::to_string))
                    .flatten(),
                response: Some(response),
            })
        },
    );
    let summary = Memo::new(move |_| feed.with(AgentsFeed::summary));
    let counts =
        Memo::new(move |_| summary.with(|summary| summary.as_ref().map(AgentsSummary::counts)));
    let detail_screens = RwSignal::new(0_usize);
    provide_context(AgentsContext {
        feed,
        gateway,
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
    let held_summary = HeldFeed::new();
    follow_while_visible_with(
        move || detail.get(),
        move |change: FollowChange<'_, AgentsDetail>| {
            // Known agents stay on screen until the new stream's first answer replaces them, so
            // returning to the page or losing the server moves nothing; the connection status
            // reports what is stale.
            if change.foreground_changed && !feed.with_untracked(AgentsFeed::is_known) {
                feed.set(AgentsFeed::Loading);
            }
        },
        move |detail| AgentsStream {
            feed,
            gateway,
            detail: *detail,
            held_summary,
            followed: None,
            snapshot,
        },
    );
}

/// One stream's subscription, which asks for the detail screens show.
struct AgentsStream {
    feed: RwSignal<AgentsFeed>,
    gateway: RwSignal<GatewayMachine>,
    detail: AgentsDetail,
    /// The summary response the feed shows, while it shows one.
    held_summary: HeldFeed,
    /// The feed a stream from another box than the feed's builds from its first answer on, until
    /// that answer arrives.
    followed: Option<AgentsFeed>,
    snapshot: SnapshotStore,
}

impl AgentsStream {
    /// Reports agents unavailable unless the feed already holds some, which stay on screen.
    fn mark_unavailable_unless_known(&self) {
        if !self.feed.with_untracked(AgentsFeed::is_known) {
            self.feed.set(AgentsFeed::Unavailable);
        }
    }
}

impl VisibleFeed for AgentsStream {
    type Message = WatchAgentsResponse;
    const NAME: &'static str = "agents";
    /// A server without agents closes their stream at once, so reopening backs off this far.
    const RECONNECT_DELAY_MAX_MS: u32 = 30_000;

    fn request(&mut self, client: &MimuxClient) -> stream_open::Request {
        stream_open::Request::Agents(self.detail.request(self.held_summary, client))
    }

    fn opened(&mut self, gateway: &GatewayMachine) {
        // A stream from another box than the feed's first answers whole.
        self.followed = (self.gateway.get_untracked() != *gateway).then_some(AgentsFeed::Loading);
    }

    fn receive(
        &mut self,
        gateway: &GatewayMachine,
        update: FeedUpdate<WatchAgentsResponse>,
    ) -> Result<(), UndecodableUpdate> {
        let response = match self.detail {
            AgentsDetail::Summary => {
                let unchanged = update.message.unchanged;
                match self.held_summary.receive(gateway, update, unchanged) {
                    FeedReceipt::Keep => return Ok(()),
                    FeedReceipt::Apply(response) => response,
                }
            }
            AgentsDetail::Details => {
                self.held_summary.forget();
                update.message
            }
        };
        let received = match self.followed.take() {
            Some(feed) => receive(&feed, response),
            None => self.feed.with_untracked(|feed| receive(feed, response)),
        };
        match received {
            Ok(next) => {
                self.gateway.set(gateway.clone());
                self.feed.set(next);
                self.snapshot.refreshed(AGENTS_SNAPSHOT);
                Ok(())
            }
            Err(error) => {
                self.held_summary.forget();
                Err(UndecodableUpdate::new(error))
            }
        }
    }

    fn attempt_ended(&mut self, end: StreamAttemptEnd) {
        if end == StreamAttemptEnd::OpeningFailed {
            self.mark_unavailable_unless_known();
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
