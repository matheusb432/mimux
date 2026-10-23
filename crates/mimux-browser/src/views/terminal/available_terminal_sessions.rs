use leptos::prelude::*;
use mimux_client::MimuxClient;
use mimux_models::{HostSession, RemoteHostSessions};

use super::api::refresh_terminal_sessions::{TerminalSessionListing, refresh_terminal_sessions};
use crate::shared::{error::log_error, grpc::RequestError};

#[derive(Clone, Copy)]
pub(in crate::views::terminal) struct AvailableTerminalSessionsContext {
    resource: LocalResource<Result<TerminalSessionListing, RequestError>>,
}

impl AvailableTerminalSessionsContext {
    pub(in crate::views::terminal) fn session_names(
        self,
    ) -> Option<Result<Vec<HostSession>, RequestError>> {
        self.resource
            .get()
            .map(|listing| listing.map(|listing| listing.sessions))
    }

    pub(in crate::views::terminal) fn session_names_or_empty(self) -> Vec<HostSession> {
        self.session_names()
            .and_then(Result::ok)
            .unwrap_or_default()
    }

    pub(in crate::views::terminal) fn session_names_untracked(
        self,
    ) -> Option<Result<Vec<HostSession>, RequestError>> {
        self.resource
            .get_untracked()
            .map(|listing| listing.map(|listing| listing.sessions))
    }

    /// Each configured host's latest listing, in configuration order.
    pub(in crate::views::terminal) fn remote_hosts(self) -> Vec<RemoteHostSessions> {
        self.resource.with(|listing| {
            listing
                .as_ref()
                .and_then(|listing| listing.as_ref().ok())
                .map(|listing| listing.remote_hosts.clone())
                .unwrap_or_default()
        })
    }

    pub(in crate::views::terminal) fn contains(self, session: &HostSession) -> bool {
        self.resource.with(|listing| {
            listing
                .as_ref()
                .and_then(|listing| listing.as_ref().ok())
                .is_some_and(|listing| listing.sessions.contains(session))
        })
    }

    pub(in crate::views::terminal) fn refetch(self) {
        self.resource.refetch();
    }

    pub(in crate::views::terminal) fn insert_created_session(self, session: &HostSession) {
        self.resource.update(|result| {
            if let Some(Ok(listing)) = result
                && !listing.sessions.contains(session)
            {
                listing.sessions.push(session.clone());
            }
        });
        self.refetch();
    }

    pub(in crate::views::terminal) fn remove_deleted_session(self, session: &HostSession) {
        self.resource.update(|result| {
            if let Some(Ok(listing)) = result {
                listing.sessions.retain(|available| available != session);
            }
        });
        self.refetch();
    }
}

pub(crate) fn provide_available_terminal_sessions() {
    let grpc_client = expect_context::<MimuxClient>();
    let resource = LocalResource::new(move || {
        let grpc_client = grpc_client.clone();
        async move { refresh_terminal_sessions(&grpc_client).await }
    });
    Effect::new(move |_| {
        if let Some(Err(error)) = resource.get() {
            log_error("loading available terminal sessions", error);
        }
    });
    provide_context(AvailableTerminalSessionsContext { resource });
}
