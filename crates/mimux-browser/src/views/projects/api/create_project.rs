use std::rc::Rc;

use leptos::prelude::*;
use leptos_fetch::QueryClient;
use mimux_client::{MimuxClient, request};
use mimux_models::ProjectId;
use mimux_wire::pb::CreateProjectRequest;

use super::query::reconcile_project_queries_after_mutation;
use crate::{shared::grpc::RequestError, views::projects::ProjectMetadata};

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct CreateProject {
    pub(crate) profile_id: Option<mimux_models::ProfileId>,
    pub(crate) project_id: ProjectId,
    pub(crate) metadata: ProjectMetadata,
}

async fn create_project(
    grpc_client: &MimuxClient,
    input: &CreateProject,
) -> Result<(), RequestError> {
    grpc_client
        .projects()
        .create_project(request(CreateProjectRequest {
            profile_id: input.profile_id.map(|id| *id.as_ref()),
            project_id: input.project_id.to_string(),
            display_name: input.metadata.display_name.to_string(),
            directory: input.metadata.directory.to_string(),
            mux_session_name: input.metadata.mux_session_name.to_string(),
            color: None,
            upload_directory: Some((&input.metadata.upload_directory).into()),
            viewable_extensions: input
                .metadata
                .viewable_extensions
                .as_slice()
                .iter()
                .map(ToString::to_string)
                .collect(),
            file_ignore_mode: mimux_wire::pb::ProjectFileIgnoreMode::from(
                input.metadata.file_ignore_mode,
            )
            .into(),
            terminal_layout: Some(input.metadata.terminal_layout.into()),
            push_notifications: Some(
                mimux_wire::pb::ProjectPushNotifications::from(input.metadata.push_notifications)
                    .into(),
            ),
        }))
        .await?;
    Ok(())
}

pub(crate) fn use_create_project(
    on_result: impl Fn(Result<(), RequestError>) + 'static,
) -> Action<CreateProject, ()> {
    let grpc_client = expect_context::<MimuxClient>();
    let query_client = expect_context::<QueryClient>();
    let on_result = Rc::new(on_result);

    Action::new_local(move |input: &CreateProject| {
        let grpc_client = grpc_client.clone();
        let query_client = query_client;
        let input = input.clone();
        let on_result = Rc::clone(&on_result);
        async move {
            let result = create_project(&grpc_client, &input).await;
            reconcile_project_queries_after_mutation(query_client, &result).await;
            if input.profile_id.is_some() {
                crate::views::profiles::api::query::reconcile_profile_queries_after_mutation(
                    query_client,
                    &result,
                )
                .await;
            }
            on_result(result);
        }
    })
}
