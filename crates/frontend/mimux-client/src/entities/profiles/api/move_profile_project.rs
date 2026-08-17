use std::rc::Rc;

use leptos::prelude::*;
use leptos_fetch::QueryClient;
use mimux_models::{ProfileName, ProjectId, ProjectMoveDirection};
use mimux_wire::{MoveProfileProjectApiError, MoveProfileProjectRequest};

use super::query::reconcile_profile_queries_after_mutation;
use crate::shared::http::{client_api_error::EndpointApiError, http_client::HttpClient};

pub(crate) type MoveProfileProjectRequestError = EndpointApiError<MoveProfileProjectApiError>;

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct MoveProfileProject {
    pub profile_name: ProfileName,
    pub project_id: ProjectId,
    pub position: u32,
    pub direction: ProjectMoveDirection,
    pub adjacent_project_id: ProjectId,
}

pub(crate) fn use_move_profile_project(
    on_result: impl Fn(Result<(), MoveProfileProjectRequestError>) + 'static,
) -> Action<MoveProfileProject, ()> {
    let http_client = expect_context::<HttpClient>();
    let query_client = expect_context::<QueryClient>();
    let on_result = Rc::new(on_result);

    Action::new_local(move |input: &MoveProfileProject| {
        let http_client = http_client.clone();
        let query_client = query_client;
        let input = input.clone();
        let on_result = Rc::clone(&on_result);
        async move {
            let result = http_client
                .patch_json_with_api_error(
                    "/profiles/projects",
                    &MoveProfileProjectRequest {
                        profile_name: input.profile_name,
                        project_id: input.project_id,
                        position: input.position,
                        direction: input.direction,
                        adjacent_project_id: input.adjacent_project_id,
                    },
                )
                .await;
            reconcile_profile_queries_after_mutation(query_client, &result).await;
            on_result(result);
        }
    })
}
