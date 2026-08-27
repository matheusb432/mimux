use std::rc::Rc;

use leptos::prelude::*;
use leptos_fetch::QueryClient;
use mimux_client::{MimuxClient, request};
use mimux_models::{ProfileName, ProjectId, ProjectMoveDirection};
use mimux_wire::v1::{self, MoveProfileProjectRequest};

use super::query::reconcile_profile_queries_after_mutation;
use crate::shared::grpc::{EndpointApiError, endpoint_error};

pub(crate) type MoveProfileProjectRequestError = EndpointApiError;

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
    let grpc_client = expect_context::<MimuxClient>();
    let query_client = expect_context::<QueryClient>();
    let on_result = Rc::new(on_result);

    Action::new_local(move |input: &MoveProfileProject| {
        let grpc_client = grpc_client.clone();
        let query_client = query_client;
        let input = input.clone();
        let on_result = Rc::clone(&on_result);
        async move {
            let direction = match input.direction {
                ProjectMoveDirection::Up => v1::ProjectMoveDirection::Up,
                ProjectMoveDirection::Down => v1::ProjectMoveDirection::Down,
            };
            let result = grpc_client
                .profiles()
                .move_profile_project(request(MoveProfileProjectRequest {
                    profile_name: input.profile_name.as_str().to_owned(),
                    project_id: input.project_id.to_string(),
                    position: input.position,
                    direction: direction.into(),
                    adjacent_project_id: input.adjacent_project_id.to_string(),
                }))
                .await
                .map(|_| ())
                .map_err(endpoint_error);
            reconcile_profile_queries_after_mutation(query_client, &result).await;
            on_result(result);
        }
    })
}
