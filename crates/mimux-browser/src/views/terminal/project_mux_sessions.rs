use leptos::prelude::*;
use mimux_client::MimuxClient;
use mimux_models::{ProjectMuxSessions, SessionName};

use super::api::project_mux_sessions::{
    ListProjectMuxSessionsRequestError, list_project_mux_sessions,
};
use crate::shared::grpc::log_request_error;

#[derive(Clone, Copy)]
pub(in crate::views::terminal) struct ProjectMuxSessionsContext {
    resource: LocalResource<Result<Vec<ProjectMuxSessions>, ListProjectMuxSessionsRequestError>>,
}

impl ProjectMuxSessionsContext {
    pub(in crate::views::terminal) fn groups(
        self,
    ) -> Option<Result<Vec<ProjectMuxSessions>, ListProjectMuxSessionsRequestError>> {
        self.resource.get()
    }

    pub(in crate::views::terminal) fn groups_untracked(
        self,
    ) -> Option<Result<Vec<ProjectMuxSessions>, ListProjectMuxSessionsRequestError>> {
        self.resource.get_untracked()
    }

    pub(in crate::views::terminal) fn find_for_session(
        self,
        session_name: &SessionName,
    ) -> Option<ProjectMuxSessions> {
        self.groups()?
            .ok()?
            .into_iter()
            .find(|group| group.contains(session_name))
    }

    pub(in crate::views::terminal) fn find_for_session_untracked(
        self,
        session_name: &SessionName,
    ) -> Option<ProjectMuxSessions> {
        self.groups_untracked()?
            .ok()?
            .into_iter()
            .find(|group| group.contains(session_name))
    }

    pub(in crate::views::terminal) fn refetch(self) {
        self.resource.refetch();
    }
}

pub(crate) fn provide_project_mux_sessions() {
    let grpc_client = expect_context::<MimuxClient>();
    let resource = LocalResource::new(move || {
        let grpc_client = grpc_client.clone();
        async move { list_project_mux_sessions(&grpc_client).await }
    });
    Effect::new(move |_| {
        if let Some(Err(error)) = resource.get() {
            log_request_error("loading project multiplexer sessions", &error);
        }
    });
    provide_context(ProjectMuxSessionsContext { resource });
}
