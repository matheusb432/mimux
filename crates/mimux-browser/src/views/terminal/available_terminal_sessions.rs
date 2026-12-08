use leptos::prelude::*;
use mimux_client::MimuxClient;
use mimux_models::{
    GatewayMachine, HostSession, MachineName, RemoteHost, RemoteHostListing, RemoteHostSessions,
};
use mimux_transport::client::ConnState;
use mimux_wire::{
    pb::{WatchRemoteHostsRequest, WatchRemoteHostsResponse, stream_open},
    terminal::TerminalRejection,
};

use super::{
    api::refresh_terminal_sessions::{TerminalSessionListing, refresh_terminal_sessions},
    terminal_model::away_hosts::AwayHosts,
    terminal_state::{TerminalFailure, TerminalSession},
};
use crate::shared::{
    error::log_error,
    grpc::RequestError,
    snapshot_store::{SnapshotStore, snapshot_format::SnapshotEntryName},
    streaming::{
        FeedUpdate,
        held_feed::{FeedReceipt, HeldFeed},
        visible_feed::{FollowChange, UndecodableUpdate, VisibleFeed, follow_while_visible_with},
    },
};

const SESSIONS_SNAPSHOT: SnapshotEntryName = SnapshotEntryName::new("sessions.workspace");
/// The listing a per-origin snapshot kept, which names its box's sessions without a host.
const LEGACY_SESSIONS_SNAPSHOT: SnapshotEntryName = SnapshotEntryName::new("sessions");

/// A listing with the box that answered it, so its sessions keep naming their machine.
#[derive(Clone, PartialEq, prost::Message)]
struct SavedSessionListing {
    #[prost(string, optional, tag = "1")]
    machine: Option<String>,
    #[prost(message, optional, tag = "2")]
    listing: Option<mimux_wire::pb::ListTerminalSessionsResponse>,
}

impl SavedSessionListing {
    fn new(listing: &TerminalSessionListing) -> Self {
        Self {
            machine: listing.gateway.name().map(ToString::to_string),
            listing: Some(listing.into()),
        }
    }

    fn decode(self) -> Option<TerminalSessionListing> {
        let machine = self.machine.map(MachineName::try_new).transpose().ok()?;
        TerminalSessionListing::decode(self.listing?, GatewayMachine::new(machine)).ok()
    }
}

#[derive(Clone, Copy)]
struct ListingRead {
    local_generation: u64,
    remote_generation: u64,
}

#[derive(Clone, Debug, Default)]
struct AvailableSessionsState {
    listing: Option<Result<TerminalSessionListing, RequestError>>,
    remote_hosts: Vec<RemoteHostSessions>,
    local_generation: u64,
    remote_generation: u64,
}

impl AvailableSessionsState {
    fn begin_read(&mut self) -> ListingRead {
        self.local_generation = self.local_generation.wrapping_add(1);
        ListingRead {
            local_generation: self.local_generation,
            remote_generation: self.remote_generation,
        }
    }

    fn finish_read(
        &mut self,
        read: ListingRead,
        result: Result<TerminalSessionListing, RequestError>,
    ) -> Result<(), RequestError> {
        if read.local_generation != self.local_generation {
            return Ok(());
        }
        match result {
            Ok(mut listing) => {
                if read.remote_generation == self.remote_generation {
                    self.remote_hosts.clone_from(&listing.remote_hosts);
                }
                listing.remote_hosts.clone_from(&self.remote_hosts);
                self.listing = Some(Ok(listing));
                self.merge_remote_sessions();
                Ok(())
            }
            Err(error) => {
                if !matches!(self.listing, Some(Ok(_))) {
                    self.listing = Some(Err(error.clone()));
                }
                Err(error)
            }
        }
    }

    fn receive_remote_hosts(&mut self, hosts: Vec<RemoteHostSessions>) {
        self.keep_remote_hosts();
        self.remote_hosts = hosts;
        self.merge_remote_sessions();
    }

    /// Takes the stream's word that the hosts held are current, which outranks reads already
    /// under way as a new snapshot would.
    const fn keep_remote_hosts(&mut self) {
        self.remote_generation = self.remote_generation.wrapping_add(1);
    }

    fn merge_remote_sessions(&mut self) {
        let Some(Ok(listing)) = &mut self.listing else {
            return;
        };
        let gateway = listing.gateway.clone();
        listing
            .sessions
            .retain(|session| gateway.runs(session.host()));
        listing.remote_hosts.clone_from(&self.remote_hosts);
        for host in &self.remote_hosts {
            if let RemoteHostListing::Running(sessions) = &host.listing {
                listing.sessions.extend(
                    sessions
                        .iter()
                        .map(|session| HostSession::remote(host.host.clone(), session.clone())),
                );
            }
        }
    }

    fn mutate_session(&mut self, session: &HostSession, created: bool) {
        self.local_generation = self.local_generation.wrapping_add(1);
        let gateway = match &self.listing {
            Some(Ok(listing)) => listing.gateway.clone(),
            _ => GatewayMachine::default(),
        };
        let remote = !gateway.runs(session.host());
        if remote {
            self.remote_generation = self.remote_generation.wrapping_add(1);
        }
        if let Some(host) = session.host().filter(|_| remote)
            && let Some(host) = self
                .remote_hosts
                .iter_mut()
                .find(|state| &state.host == host)
            && let RemoteHostListing::Running(sessions) = &mut host.listing
        {
            sessions.retain(|name| name != session.name());
            if created {
                sessions.push(session.name().clone());
            }
        }
        if let Some(Ok(listing)) = &mut self.listing {
            listing.sessions.retain(|available| available != session);
            if created {
                listing.sessions.push(session.clone());
            }
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct AvailableTerminalSessionsContext {
    resource: LocalResource<(ListingRead, Result<TerminalSessionListing, RequestError>)>,
    state: RwSignal<AvailableSessionsState>,
    held_remote_hosts: HeldFeed,
    /// Set while the activity stream is connected and its last snapshot knows this machine's
    /// sessions, since it reloads the listing when they move, which makes reloading it on each
    /// return to the page redundant.
    sessions_followed_by_activity: StoredValue<bool>,
}

impl AvailableTerminalSessionsContext {
    pub(in crate::views::terminal) fn session_names(
        self,
    ) -> Option<Result<Vec<HostSession>, RequestError>> {
        self.state.with(|state| {
            state.listing.as_ref().map(|listing| {
                listing
                    .as_ref()
                    .map(|listing| listing.sessions.clone())
                    .map_err(Clone::clone)
            })
        })
    }

    pub(in crate::views::terminal) fn session_names_or_empty(self) -> Vec<HostSession> {
        self.session_names()
            .and_then(Result::ok)
            .unwrap_or_default()
    }

    pub(in crate::views::terminal) fn session_names_untracked(
        self,
    ) -> Option<Result<Vec<HostSession>, RequestError>> {
        self.state.with_untracked(|state| {
            state.listing.as_ref().map(|listing| {
                listing
                    .as_ref()
                    .map(|listing| listing.sessions.clone())
                    .map_err(Clone::clone)
            })
        })
    }

    pub(crate) fn remote_hosts(self) -> Vec<RemoteHostSessions> {
        self.state.with(|state| state.remote_hosts.clone())
    }

    /// The sessions of hosts that are not answering, which lists show as unavailable.
    pub(in crate::views::terminal) fn unavailable_sessions(self) -> Vec<HostSession> {
        self.state
            .with(|state| unavailable_sessions(&state.remote_hosts))
    }

    /// The configured hosts that are away, with why and since when.
    pub(crate) fn away_hosts(self) -> AwayHosts {
        self.state
            .with(|state| AwayHosts::from_remote_hosts(&state.remote_hosts))
    }

    pub(crate) fn away_hosts_untracked(self) -> AwayHosts {
        self.state
            .with_untracked(|state| AwayHosts::from_remote_hosts(&state.remote_hosts))
    }

    pub(in crate::views::terminal) fn is_unavailable(self, session: &HostSession) -> bool {
        self.state
            .with(|state| unavailable_sessions(&state.remote_hosts).contains(session))
    }

    pub(in crate::views::terminal) fn contains(self, session: &HostSession) -> bool {
        self.state.with(|state| {
            state
                .listing
                .as_ref()
                .and_then(|listing| listing.as_ref().ok())
                .is_some_and(|listing| listing.sessions.contains(session))
        })
    }

    pub(crate) fn refetch(self) {
        self.resource.refetch();
    }

    pub(in crate::views::terminal) fn follow_sessions_from_activity(self, following: bool) {
        self.sessions_followed_by_activity.set_value(following);
    }

    pub(crate) fn insert_created_session(self, session: &HostSession) {
        self.held_remote_hosts.forget();
        self.state
            .update(|state| state.mutate_session(session, true));
        self.refetch();
    }

    pub(in crate::views::terminal) fn remove_deleted_session(self, session: &HostSession) {
        self.held_remote_hosts.forget();
        self.state
            .update(|state| state.mutate_session(session, false));
        self.refetch();
    }
}

pub(crate) fn provide_available_terminal_sessions() {
    let grpc_client = expect_context::<MimuxClient>();
    let snapshot = expect_context::<SnapshotStore>();
    let saved = snapshot
        .restore::<SavedSessionListing>(SESSIONS_SNAPSHOT)
        .and_then(SavedSessionListing::decode)
        .or_else(|| {
            let legacy = snapshot.restore_legacy::<mimux_wire::pb::ListTerminalSessionsResponse>(
                LEGACY_SESSIONS_SNAPSHOT,
                SESSIONS_SNAPSHOT,
            )?;
            TerminalSessionListing::decode(legacy, snapshot.legacy_machine()).ok()
        });
    let state = RwSignal::new(AvailableSessionsState {
        remote_hosts: saved
            .as_ref()
            .map_or_default(|listing| listing.remote_hosts.clone()),
        listing: saved.map(Ok),
        ..AvailableSessionsState::default()
    });
    snapshot.follow(
        SESSIONS_SNAPSHOT,
        move || state.track(),
        move || {
            state
                .try_with_untracked(|state| match &state.listing {
                    Some(Ok(listing)) => Some(SavedSessionListing::new(listing)),
                    _ => None,
                })
                .flatten()
        },
    );
    let resource_client = grpc_client.clone();
    let resource = LocalResource::new(move || {
        let read = state.write().begin_read();
        let grpc_client = resource_client.clone();
        async move { (read, refresh_terminal_sessions(&grpc_client).await) }
    });
    let held_remote_hosts = HeldFeed::new();
    Effect::new(move |_| {
        let Some((read, result)) = resource.get() else {
            return;
        };
        let hosts_streamed = state.with_untracked(|state| state.remote_hosts.clone());
        let answered = result.is_ok();
        if let Some(Err(error)) = state.try_update(|state| state.finish_read(read, result)) {
            log_error("loading available terminal sessions", error);
        }
        if answered {
            snapshot.refreshed(SESSIONS_SNAPSHOT);
        }
        if state.with_untracked(|state| state.remote_hosts != hosts_streamed) {
            held_remote_hosts.forget();
        }
    });
    let context = AvailableTerminalSessionsContext {
        resource,
        state,
        held_remote_hosts,
        sessions_followed_by_activity: StoredValue::new(false),
    };
    provide_context(context);
    follow_remote_hosts(context);
    retry_terminals_whose_sessions_return(context);
    retry_terminals_on_hosts_that_answer(context);
}

/// The sessions each host that is not answering listed last, for the hosts this box reached
/// before. They stay apart from the running sessions, so a host that answers again lists them as
/// returned.
fn unavailable_sessions(remote_hosts: &[RemoteHostSessions]) -> Vec<HostSession> {
    remote_hosts
        .iter()
        .filter(|state| {
            state
                .unavailable()
                .is_some_and(|unavailable| unavailable.last_reached().is_some())
        })
        .flat_map(|state| {
            state
                .listing
                .sessions_last_known()
                .iter()
                .map(|session| HostSession::remote(state.host.clone(), session.clone()))
        })
        .collect()
}

/// The sessions `current` lists that `previous` did not, as when the machine that runs them
/// answers again.
fn returned_sessions(previous: &[HostSession], current: &[HostSession]) -> Vec<HostSession> {
    current
        .iter()
        .filter(|session| !previous.contains(session))
        .cloned()
        .collect()
}

/// Reconnects an open terminal that gave up while its session was not listed, as while the
/// machine that runs it was off, once the session is listed again.
fn retry_terminals_whose_sessions_return(context: AvailableTerminalSessionsContext) {
    let terminal = expect_context::<super::terminal_state::TerminalSessionsContext>();
    let has_failed = move |session: &HostSession| {
        terminal.sessions.with_untracked(|sessions| {
            sessions
                .find(session)
                .is_some_and(|open| matches!(open.connection, ConnState::Failed(_)))
        })
    };
    Effect::new(move |previous: Option<Vec<HostSession>>| {
        let current = context.session_names_or_empty();
        returned_sessions(previous.as_deref().unwrap_or(&current), &current)
            .iter()
            .filter(|session| has_failed(session))
            .for_each(|session| terminal.retry_terminal(session));
        current
    });
}

/// The open terminals to try again once `current` lists the hosts: each refused because its host
/// was not answering, once `current` shows the host answering since, whether or not a listing
/// in between held it as not answering; and each that gave up or is reconnecting on a host that
/// answers again after `previous` held it as not answering.
fn terminals_on_hosts_that_answer(
    previous: &[RemoteHostSessions],
    current: &[RemoteHostSessions],
    terminals: &[TerminalSession],
) -> Vec<HostSession> {
    let listing = |hosts: &'_ [RemoteHostSessions], host: &RemoteHost| {
        hosts.iter().find(|state| &state.host == host).cloned()
    };
    terminals
        .iter()
        .filter(|terminal| {
            let Some(host) = terminal.name.host() else {
                return false;
            };
            let Some(now) = listing(current, host) else {
                return false;
            };
            match (terminal.connection, terminal.failure()) {
                (
                    ConnState::Failed(_),
                    Some(TerminalFailure::Rejected(TerminalRejection::HostUnavailable(refusal))),
                ) => refusal.answered_in(&now),
                (ConnState::Failed(_) | ConnState::Reconnecting { .. }, _) => {
                    listing(previous, host)
                        .is_some_and(|before| now.listing.answers_again_after(&before.listing))
                }
                _ => false,
            }
        })
        .map(|terminal| terminal.name.clone())
        .collect()
}

/// Reconnects the open terminals on a host that answers again, without waiting for the user's
/// retry: a tab the host's absence refused, and one that gave up or is reconnecting while the
/// host was not answering. Tabs that are not mounted connect when shown.
fn retry_terminals_on_hosts_that_answer(context: AvailableTerminalSessionsContext) {
    let terminal = expect_context::<super::terminal_state::TerminalSessionsContext>();
    Effect::new(move |previous: Option<Vec<RemoteHostSessions>>| {
        let current = context.remote_hosts();
        terminal
            .sessions
            .with(|sessions| {
                terminals_on_hosts_that_answer(
                    previous.as_deref().unwrap_or(&current),
                    &current,
                    sessions.sessions(),
                )
            })
            .iter()
            .for_each(|session| terminal.retry_terminal(session));
        current
    });
}

fn follow_remote_hosts(context: AvailableTerminalSessionsContext) {
    follow_while_visible_with(
        || (),
        move |change: FollowChange<'_, ()>| {
            // The resource's own first read covers launch; later foregrounds refresh this
            // machine's sessions, which the remote hosts stream does not carry.
            if change.visible && !change.first && !context.sessions_followed_by_activity.get_value()
            {
                context.refetch();
            }
        },
        move |()| RemoteHostsStream { context },
    );
}

struct RemoteHostsStream {
    context: AvailableTerminalSessionsContext,
}

impl VisibleFeed for RemoteHostsStream {
    type Message = WatchRemoteHostsResponse;
    const NAME: &'static str = "remote hosts";
    const RECONNECT_DELAY_MAX_MS: u32 = 5_000;

    fn request(&mut self, client: &MimuxClient) -> stream_open::Request {
        stream_open::Request::RemoteHosts(WatchRemoteHostsRequest {
            held_fingerprint: self.context.held_remote_hosts.request(client),
        })
    }

    fn receive(
        &mut self,
        gateway: &GatewayMachine,
        update: FeedUpdate<WatchRemoteHostsResponse>,
    ) -> Result<(), UndecodableUpdate> {
        let context = self.context;
        let unchanged = update.message.unchanged;
        let FeedReceipt::Apply(update) = context
            .held_remote_hosts
            .receive(gateway, update, unchanged)
        else {
            context
                .state
                .update(AvailableSessionsState::keep_remote_hosts);
            return Ok(());
        };
        let hosts = update
            .remote_hosts
            .into_iter()
            .map(RemoteHostSessions::try_from)
            .collect::<Result<Vec<_>, _>>()
            .map_err(|error| {
                context.held_remote_hosts.forget();
                UndecodableUpdate::new(error)
            })?;
        context
            .state
            .update(|state| state.receive_remote_hosts(hosts));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use mimux_models::{RemoteHost, SessionName};

    use super::*;

    fn local(name: &str) -> HostSession {
        HostSession::local(SessionName::try_new(name.to_owned()).unwrap())
    }

    fn remote_host(name: &str, sessions: &[&str]) -> RemoteHostSessions {
        RemoteHostSessions {
            host: RemoteHost::try_new(name.to_owned()).unwrap(),
            listing: RemoteHostListing::Running(
                sessions
                    .iter()
                    .map(|name| SessionName::try_new((*name).to_owned()).unwrap())
                    .collect(),
            ),
            connection: mimux_models::RemoteHostConnection::default(),
            wake: mimux_models::RemoteHostWake::default(),
            wakeable_hosts: Vec::new(),
        }
    }

    fn listing(local_names: &[&str], hosts: Vec<RemoteHostSessions>) -> TerminalSessionListing {
        TerminalSessionListing {
            gateway: GatewayMachine::default(),
            sessions: local_names.iter().map(|name| local(name)).collect(),
            remote_hosts: hosts,
        }
    }

    fn sessions(state: &AvailableSessionsState) -> Vec<HostSession> {
        state
            .listing
            .as_ref()
            .unwrap()
            .as_ref()
            .unwrap()
            .sessions
            .clone()
    }

    fn machine(name: &str) -> GatewayMachine {
        GatewayMachine::new(Some(MachineName::try_new(name.to_owned()).unwrap()))
    }

    fn named(host: &str, name: &str) -> HostSession {
        HostSession::remote(
            RemoteHost::try_new(host.to_owned()).unwrap(),
            SessionName::try_new(name.to_owned()).unwrap(),
        )
    }

    fn at(millis: i64) -> mimux_models::RemoteHostTime {
        mimux_models::RemoteHostTime::from_unix_millis(millis)
    }

    /// `tower` as a listing shows it: answering, last answered at `answered_at`, or not
    /// answering since its first failure at `failed_at` after an answer at `answered_at`.
    fn tower(answered_at: i64, failed_at: Option<i64>) -> RemoteHostSessions {
        let mut connection = mimux_models::RemoteHostConnection::default();
        connection.observe_success(at(answered_at));
        let listing = match failed_at {
            Some(failed_at) => {
                connection.observe_failure(at(failed_at));
                RemoteHostListing::Unreachable {
                    reason: "timed out".to_owned(),
                    cause: mimux_models::RemoteHostUnavailableCause::AsleepOrOff,
                    last_known_sessions: Vec::new(),
                }
            }
            None => RemoteHostListing::Running(Vec::new()),
        };
        RemoteHostSessions {
            connection,
            listing,
            ..remote_host("tower", &[])
        }
    }

    /// Open terminals on `tower`, each in its state: `mux` refused while `tower` was not
    /// answering since 2 000, `logs` gave up reconnecting, `notes` is reconnecting, `shell` is
    /// attached.
    fn open_terminals() -> super::super::terminal_state::TerminalSessions {
        let mut terminals = super::super::terminal_state::TerminalSessions::default();
        for name in ["mux", "logs", "notes", "shell"] {
            terminals.open(named("tower", name)).unwrap();
        }
        let generation = |terminals: &super::super::terminal_state::TerminalSessions, name| {
            terminals.find(&named("tower", name)).unwrap().generation
        };
        let refusal = tower(1_000, Some(2_000)).unavailable().unwrap();
        let mux = generation(&terminals, "mux");
        terminals.set_failure(
            &named("tower", "mux"),
            mux,
            TerminalFailure::Rejected(TerminalRejection::HostUnavailable(refusal)),
        );
        let logs = generation(&terminals, "logs");
        terminals.set_failure(
            &named("tower", "logs"),
            logs,
            TerminalFailure::RetryExhausted,
        );
        let notes = generation(&terminals, "notes");
        terminals.set_connection(
            &named("tower", "notes"),
            notes,
            ConnState::Reconnecting {
                attempt: mimux_transport::limits::ReconnectAttempt::First,
            },
        );
        let shell = generation(&terminals, "shell");
        terminals.set_connection(&named("tower", "shell"), shell, ConnState::Connected);
        terminals
    }

    #[test]
    fn a_host_that_answers_again_reconnects_its_refused_and_failed_terminals() {
        let terminals = open_terminals();
        assert_eq!(
            terminals_on_hosts_that_answer(
                &[tower(1_000, Some(2_000))],
                &[tower(3_000, None)],
                terminals.sessions(),
            ),
            [
                named("tower", "mux"),
                named("tower", "logs"),
                named("tower", "notes")
            ]
        );
        assert_eq!(
            terminals_on_hosts_that_answer(
                &[tower(1_000, Some(2_000))],
                &[tower(1_000, Some(2_000))],
                terminals.sessions(),
            ),
            [],
            "nothing reconnects while the host is still not answering"
        );
    }

    #[test]
    fn a_refused_terminal_reconnects_once_its_host_answered_since_even_unseen_going_away() {
        let terminals = open_terminals();
        assert_eq!(
            terminals_on_hosts_that_answer(
                &[tower(1_000, None)],
                &[tower(3_000, None)],
                terminals.sessions(),
            ),
            [named("tower", "mux")],
            "a refusal from an outage the listings never showed ends with a newer answer"
        );
        assert_eq!(
            terminals_on_hosts_that_answer(
                &[tower(1_000, None)],
                &[tower(1_000, None)],
                terminals.sessions(),
            ),
            [],
            "a listing older than the refusal does not retry it"
        );
    }

    #[test]
    fn sessions_listed_again_are_the_ones_whose_terminals_reconnect() {
        assert_eq!(
            returned_sessions(
                &[named("gus", "mux")],
                &[named("gus", "mux"), named("tower", "mux")]
            ),
            [named("tower", "mux")]
        );
        assert_eq!(returned_sessions(&[named("tower", "mux")], &[]), []);
    }

    #[test]
    fn a_listing_names_the_answering_box_and_its_saved_form_keeps_naming_it() {
        let response = mimux_wire::pb::ListTerminalSessionsResponse {
            session_names: vec!["mux".to_owned()],
            remote_hosts: vec![remote_host("gus", &["mux"]).into()],
        };
        let listing = TerminalSessionListing::decode(response.clone(), machine("tower")).unwrap();
        assert_eq!(
            listing.sessions,
            [named("tower", "mux"), named("gus", "mux")]
        );
        assert_eq!(
            SavedSessionListing::new(&listing).decode(),
            Some(listing.clone())
        );
        assert_eq!(
            TerminalSessionListing::decode(response, machine("gus"))
                .unwrap()
                .sessions[0],
            named("gus", "mux"),
            "a migrated per-origin snapshot names its box's sessions by that box"
        );
    }

    #[test]
    fn the_box_the_app_left_lists_no_running_session_while_it_is_off() {
        let mut state = AvailableSessionsState::default();
        let read = state.begin_read();
        let on_gus = TerminalSessionListing::decode(
            mimux_wire::pb::ListTerminalSessionsResponse {
                session_names: vec!["mux".to_owned()],
                remote_hosts: vec![remote_host("tower", &["mux"]).into()],
            },
            machine("gus"),
        )
        .unwrap();
        state.finish_read(read, Ok(on_gus)).unwrap();
        assert_eq!(
            sessions(&state),
            [named("gus", "mux"), named("tower", "mux")]
        );
        state.receive_remote_hosts(vec![RemoteHostSessions {
            listing: RemoteHostListing::Unreachable {
                cause: mimux_models::RemoteHostUnavailableCause::NotAnswering,
                reason: "off".to_owned(),
                last_known_sessions: Vec::new(),
            },
            ..remote_host("tower", &[])
        }]);
        assert_eq!(sessions(&state), [named("gus", "mux")]);
        state.mutate_session(&named("gus", "mux-2"), true);
        assert_eq!(
            sessions(&state),
            [named("gus", "mux"), named("gus", "mux-2")],
            "a session started on the box the app calls is one of its own"
        );
    }

    #[test]
    fn a_host_reached_before_keeps_its_sessions_listed_as_unavailable_apart_from_running_ones() {
        let mut state = AvailableSessionsState::default();
        let read = state.begin_read();
        state
            .finish_read(
                read,
                Ok(listing(&["local"], vec![remote_host("notebook", &["mux"])])),
            )
            .unwrap();
        let mut reached = mimux_models::RemoteHostConnection::default();
        reached.observe_success(mimux_models::RemoteHostTime::from_unix_millis(1_000));
        reached.observe_failure(mimux_models::RemoteHostTime::from_unix_millis(2_000));
        let asleep = |connection| RemoteHostSessions {
            listing: RemoteHostListing::Unreachable {
                cause: mimux_models::RemoteHostUnavailableCause::NotAnswering,
                reason: "ssh: connect to host notebook port 22: Connection timed out".to_owned(),
                last_known_sessions: vec![SessionName::try_new("mux".to_owned()).unwrap()],
            },
            connection,
            ..remote_host("notebook", &[])
        };
        state.receive_remote_hosts(vec![asleep(reached)]);
        assert_eq!(sessions(&state), [local("local")]);
        assert_eq!(
            unavailable_sessions(&state.remote_hosts),
            [named("notebook", "mux")]
        );

        let before = sessions(&state);
        state.receive_remote_hosts(vec![remote_host("notebook", &["mux"])]);
        assert_eq!(unavailable_sessions(&state.remote_hosts), []);
        assert_eq!(
            returned_sessions(&before, &sessions(&state)),
            [named("notebook", "mux")],
            "a host that answers again lists its sessions as returned"
        );

        assert_eq!(
            unavailable_sessions(&[asleep(mimux_models::RemoteHostConnection::default())]),
            [],
            "a host never reached has no sessions to keep"
        );
    }

    #[test]
    fn hosts_the_stream_says_are_current_outrank_a_read_already_under_way() {
        let mut state = AvailableSessionsState::default();
        state.receive_remote_hosts(vec![remote_host("notebook", &["current"])]);
        let read = state.begin_read();
        state.keep_remote_hosts();
        state
            .finish_read(
                read,
                Ok(listing(
                    &["local"],
                    vec![remote_host("notebook", &["stale"])],
                )),
            )
            .unwrap();
        assert_eq!(state.remote_hosts, [remote_host("notebook", &["current"])]);
    }

    #[test]
    fn live_remote_snapshot_supersedes_remote_read_without_discarding_local_result() {
        let mut state = AvailableSessionsState::default();
        let read = state.begin_read();
        let current = remote_host("notebook", &["current"]);
        state.receive_remote_hosts(vec![current.clone()]);
        state
            .finish_read(
                read,
                Ok(listing(
                    &["local"],
                    vec![remote_host("notebook", &["stale"])],
                )),
            )
            .unwrap();

        assert_eq!(
            state.remote_hosts.as_slice(),
            std::slice::from_ref(&current)
        );
        assert_eq!(
            sessions(&state),
            [
                local("local"),
                HostSession::remote(
                    current.host,
                    SessionName::try_new("current".to_owned()).unwrap()
                )
            ]
        );
    }

    #[test]
    fn latest_read_wins_and_remote_recovery_keeps_local_sessions() {
        let mut state = AvailableSessionsState::default();
        let previous_read = state.begin_read();
        let latest = state.begin_read();
        state
            .finish_read(latest, Ok(listing(&["local"], Vec::new())))
            .unwrap();
        state
            .finish_read(previous_read, Ok(listing(&["stale"], Vec::new())))
            .unwrap();
        let remote = remote_host("notebook", &["work"]);
        state.receive_remote_hosts(vec![remote.clone()]);
        assert_eq!(sessions(&state).len(), 2);
        state.receive_remote_hosts(vec![RemoteHostSessions {
            listing: RemoteHostListing::Unreachable {
                cause: mimux_models::RemoteHostUnavailableCause::NotAnswering,
                reason: "offline".to_owned(),
                last_known_sessions: remote.listing.sessions_last_known().to_vec(),
            },
            ..remote.clone()
        }]);
        assert_eq!(sessions(&state), [local("local")]);
        state.receive_remote_hosts(vec![remote]);
        assert_eq!(sessions(&state).len(), 2);
        assert_eq!(sessions(&state)[0], local("local"));
    }

    #[test]
    fn local_session_mutations_survive_remote_updates_and_invalidate_pending_reads() {
        let mut state = AvailableSessionsState::default();
        let initial = state.begin_read();
        state
            .finish_read(initial, Ok(listing(&["old"], Vec::new())))
            .unwrap();
        let previous_read = state.begin_read();
        state.mutate_session(&local("new"), true);
        state.mutate_session(&local("old"), false);
        state.receive_remote_hosts(vec![remote_host("notebook", &[])]);
        state
            .finish_read(previous_read, Ok(listing(&["old"], Vec::new())))
            .unwrap();
        assert_eq!(sessions(&state), [local("new")]);
    }

    #[test]
    fn remote_session_mutations_survive_local_refresh_and_next_live_snapshot_is_authoritative() {
        let mut state = AvailableSessionsState::default();
        let initial = state.begin_read();
        let host = remote_host("notebook", &["old"]);
        state
            .finish_read(initial, Ok(listing(&["local"], vec![host.clone()])))
            .unwrap();
        let previous_read = state.begin_read();
        let old = HostSession::remote(
            host.host.clone(),
            SessionName::try_new("old".to_owned()).unwrap(),
        );
        let new = HostSession::remote(
            host.host.clone(),
            SessionName::try_new("new".to_owned()).unwrap(),
        );
        state.mutate_session(&old, false);
        state.mutate_session(&new, true);
        // A newer local read still cannot replace remote observations made since it began.
        let refresh = state.begin_read();
        state.receive_remote_hosts(vec![remote_host("notebook", &["new"])]);
        state
            .finish_read(refresh, Ok(listing(&["local"], vec![host.clone()])))
            .unwrap();
        state
            .finish_read(previous_read, Ok(listing(&["local"], vec![host])))
            .unwrap();
        assert_eq!(sessions(&state), [local("local"), new]);
        state.receive_remote_hosts(vec![remote_host("notebook", &[])]);
        assert_eq!(sessions(&state), [local("local")]);
    }
}
