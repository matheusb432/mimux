use std::rc::Rc;

use leptos::prelude::*;
use leptos_fetch::QueryClient;
use mimux_client::{MimuxClient, request};
use mimux_models::{ProjectAppearance, ProjectId};
use mimux_wire::pb::SetProjectAppearanceRequest;

use super::query::reconcile_project_queries_after_mutation;
use crate::shared::grpc::RequestError;

#[derive(Clone)]
pub(crate) struct SetProjectAppearance {
    pub project_id: ProjectId,
    pub appearance: ProjectAppearance,
}

async fn set_project_appearance(
    grpc_client: &MimuxClient,
    input: &SetProjectAppearance,
) -> Result<(), RequestError> {
    grpc_client
        .projects()
        .set_project_appearance(request(SetProjectAppearanceRequest {
            project_id: input.project_id.to_string(),
            icon: input.appearance.icon().as_str().to_owned(),
            terminal_tab_title: mimux_wire::pb::ProjectTerminalTabTitle::from(
                input.appearance.terminal_tab_title(),
            ) as i32,
            color_override: input
                .appearance
                .color_override()
                .map(|color| color.to_string()),
        }))
        .await?;
    Ok(())
}

pub(crate) fn use_set_project_appearance(
    on_result: impl Fn(Result<(), RequestError>) + 'static,
) -> Action<SetProjectAppearance, ()> {
    let grpc_client = expect_context::<MimuxClient>();
    let query_client = expect_context::<QueryClient>();
    let on_result = Rc::new(on_result);

    Action::new_local(move |input: &SetProjectAppearance| {
        let grpc_client = grpc_client.clone();
        let query_client = query_client;
        let input = input.clone();
        let on_result = Rc::clone(&on_result);
        async move {
            let result = set_project_appearance(&grpc_client, &input).await;
            on_result(result.clone());
            reconcile_project_queries_after_mutation(query_client, &grpc_client, &result).await;
        }
    })
}
