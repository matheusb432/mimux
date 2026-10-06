use leptos::prelude::*;
use mimux_client::MimuxClient;
use mimux_models::SessionName;

use super::api::list_terminal_sessions::list_terminal_sessions;
use crate::shared::{error::log_error, grpc::RequestError};

#[derive(Clone, Copy)]
pub(in crate::views::terminal) struct AvailableTerminalSessionsContext {
    resource: LocalResource<Result<Vec<SessionName>, RequestError>>,
}

impl AvailableTerminalSessionsContext {
    pub(in crate::views::terminal) fn session_names(
        self,
    ) -> Option<Result<Vec<SessionName>, RequestError>> {
        self.resource.get()
    }

    pub(in crate::views::terminal) fn session_names_untracked(
        self,
    ) -> Option<Result<Vec<SessionName>, RequestError>> {
        self.resource.get_untracked()
    }

    pub(in crate::views::terminal) fn contains(self, session_name: &SessionName) -> bool {
        self.session_names()
            .and_then(Result::ok)
            .is_some_and(|session_names| session_names.contains(session_name))
    }

    pub(in crate::views::terminal) fn refetch(self) {
        self.resource.refetch();
    }

    pub(in crate::views::terminal) fn insert_created_session(self, name: &SessionName) {
        self.resource.update(|result| {
            if let Some(Ok(names)) = result
                && !names.contains(name)
            {
                names.push(name.clone());
            }
        });
        self.refetch();
    }

    pub(in crate::views::terminal) fn remove_deleted_session(self, name: &SessionName) {
        self.resource.update(|result| {
            if let Some(Ok(names)) = result {
                names.retain(|available| available != name);
            }
        });
        self.refetch();
    }
}

pub(crate) fn provide_available_terminal_sessions() {
    let grpc_client = expect_context::<MimuxClient>();
    let resource = LocalResource::new(move || {
        let grpc_client = grpc_client.clone();
        async move { list_terminal_sessions(&grpc_client).await }
    });
    Effect::new(move |_| {
        if let Some(Err(error)) = resource.get() {
            log_error("loading available terminal sessions", error);
        }
    });
    provide_context(AvailableTerminalSessionsContext { resource });
}
