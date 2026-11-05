use futures_util::future::{AbortHandle, Abortable};
use gloo_timers::future::TimeoutFuture;
use leptos::{prelude::*, task::spawn_local};
use mimux_client::MimuxClient;
use mimux_models::{HostSession, RemoteHostListing, RemoteHostSessions};
use mimux_wire::pb::{WatchRemoteHostsRequest, WatchRemoteHostsResponse, stream_open};

use super::api::refresh_terminal_sessions::{TerminalSessionListing, refresh_terminal_sessions};
use crate::shared::{
    error::{log_error, log_warning},
    foreground::{ForegroundContext, ForegroundGeneration},
    grpc::RequestError,
    streaming::Updates,
};

const STREAM_RECONNECT_DELAY_INITIAL_MS: u32 = 250;
const STREAM_RECONNECT_DELAY_MAX_MS: u32 = 5_000;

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
        self.remote_generation = self.remote_generation.wrapping_add(1);
        self.remote_hosts = hosts;
        self.merge_remote_sessions();
    }

    fn merge_remote_sessions(&mut self) {
        let Some(Ok(listing)) = &mut self.listing else {
            return;
        };
        listing.sessions.retain(|session| session.host().is_none());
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
        if session.host().is_some() {
            self.remote_generation = self.remote_generation.wrapping_add(1);
        }
        if let Some(host) = session.host()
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

    pub(in crate::views::terminal) fn insert_created_session(self, session: &HostSession) {
        self.state
            .update(|state| state.mutate_session(session, true));
        self.refetch();
    }

    pub(in crate::views::terminal) fn remove_deleted_session(self, session: &HostSession) {
        self.state
            .update(|state| state.mutate_session(session, false));
        self.refetch();
    }
}

pub(crate) fn provide_available_terminal_sessions() {
    let grpc_client = expect_context::<MimuxClient>();
    let state = RwSignal::new(AvailableSessionsState::default());
    let resource_client = grpc_client.clone();
    let resource = LocalResource::new(move || {
        let read = state.write().begin_read();
        let grpc_client = resource_client.clone();
        async move { (read, refresh_terminal_sessions(&grpc_client).await) }
    });
    Effect::new(move |_| {
        if let Some((read, result)) = resource.get()
            && let Some(Err(error)) = state.try_update(|state| state.finish_read(read, result))
        {
            log_error("loading available terminal sessions", error);
        }
    });
    let context = AvailableTerminalSessionsContext { resource, state };
    provide_context(context);
    follow_remote_hosts(grpc_client, context);
}

fn follow_remote_hosts(grpc_client: MimuxClient, context: AvailableTerminalSessionsContext) {
    let foreground = expect_context::<ForegroundContext>();
    let abort_handle = RwSignal::<Option<AbortHandle>, LocalStorage>::new_local(None);
    Effect::new(move |previous: Option<Option<ForegroundGeneration>>| {
        let generation = foreground.is_visible().then(|| foreground.generation());
        if previous == Some(generation) {
            return generation;
        }
        abort_stream(abort_handle);
        if generation.is_some() {
            // The resource's own first read covers launch; later foregrounds refresh this
            // machine's sessions, which the stream does not carry.
            if previous.is_some() {
                context.refetch();
            }
            let (handle, registration) = AbortHandle::new_pair();
            abort_handle.set(Some(handle));
            let grpc_client = grpc_client.clone();
            spawn_local(async move {
                let _ =
                    Abortable::new(watch_remote_hosts(grpc_client, context), registration).await;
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

async fn watch_remote_hosts(grpc_client: MimuxClient, context: AvailableTerminalSessionsContext) {
    let mut backoff = crate::shared::streaming::reconnect_backoff::ReconnectBackoff::new(
        STREAM_RECONNECT_DELAY_INITIAL_MS,
        STREAM_RECONNECT_DELAY_MAX_MS,
    );
    loop {
        let open_ms = match Updates::<WatchRemoteHostsResponse>::open(
            grpc_client.clone(),
            stream_open::Request::RemoteHosts(WatchRemoteHostsRequest {}),
        )
        .await
        {
            Ok(updates) => {
                let opened_at = crate::shared::foreground::now_ms();
                if let Err(error) = consume_remote_hosts(updates, context).await {
                    log_warning("remote hosts stream failed", error);
                }
                Some(crate::shared::foreground::now_ms().saturating_sub(opened_at))
            }
            Err(error) => {
                log_warning(
                    "opening remote hosts stream failed",
                    RequestError::from(error),
                );
                None
            }
        };
        TimeoutFuture::new(backoff.delay_after(open_ms)).await;
    }
}

async fn consume_remote_hosts(
    mut updates: Updates<WatchRemoteHostsResponse>,
    context: AvailableTerminalSessionsContext,
) -> Result<(), RequestError> {
    while let Some(update) = updates.message().await.map_err(RequestError::from)? {
        let hosts = update
            .remote_hosts
            .into_iter()
            .map(RemoteHostSessions::try_from)
            .collect::<Result<Vec<_>, _>>()
            .map_err(|_| RequestError::InvalidResponse)?;
        context
            .state
            .update(|state| state.receive_remote_hosts(hosts));
    }
    Ok(())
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
        }
    }

    fn listing(local_names: &[&str], hosts: Vec<RemoteHostSessions>) -> TerminalSessionListing {
        TerminalSessionListing {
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
