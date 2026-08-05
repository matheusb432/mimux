use std::rc::Rc;

use leptos::prelude::*;
use leptos_fetch::QueryClient;
use mimux_models::{ProfileName, SessionName};
use mimux_wire::{MoveProfileProjectRequest, ProjectMoveDirection};

use super::reconcile_profile_queries_after_mutation;
use crate::shared::http::{ClientApiError, HttpClient};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum MoveProfileProjectDirection {
    Up,
    Down,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct MoveProfileProject {
    pub profile_name: ProfileName,
    pub project_session_name: SessionName,
    pub position: u32,
    pub direction: MoveProfileProjectDirection,
    pub adjacent_project_session_name: SessionName,
}

pub(crate) fn use_move_profile_project(
    on_result: impl Fn(Result<(), ClientApiError>) + 'static,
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
                .patch_json(
                    "/profiles/projects",
                    &MoveProfileProjectRequest {
                        profile_name: input.profile_name.as_str().to_owned(),
                        project_session_name: input.project_session_name.as_ref().to_owned(),
                        position: input.position,
                        direction: match input.direction {
                            MoveProfileProjectDirection::Up => ProjectMoveDirection::Up,
                            MoveProfileProjectDirection::Down => ProjectMoveDirection::Down,
                        },
                        adjacent_project_session_name: input
                            .adjacent_project_session_name
                            .as_ref()
                            .to_owned(),
                    },
                )
                .await;
            reconcile_profile_queries_after_mutation(query_client, &result).await;
            on_result(result);
        }
    })
}
