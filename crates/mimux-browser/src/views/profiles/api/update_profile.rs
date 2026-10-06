use std::rc::Rc;

use leptos::prelude::*;
use leptos_fetch::QueryClient;
use mimux_client::{MimuxClient, request};
use mimux_models::{ProfileId, ProjectId};
use mimux_wire::pb::{
    ProfileChanges, ProfilePreconditions, ProfileProjectIds, UpdateProfileRequest,
};
use prost_types::FieldMask;

use super::query::reconcile_profile_after_update;
use crate::shared::grpc::RequestError;

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct UpdateProfile {
    pub(crate) profile_id: ProfileId,
    pub(crate) project_ids: Vec<ProjectId>,
    pub(crate) project_ids_observed: Vec<ProjectId>,
}

impl UpdateProfile {
    fn into_request(self) -> UpdateProfileRequest {
        UpdateProfileRequest {
            profile_id: *self.profile_id.as_ref(),
            changes: Some(ProfileChanges {
                projects: Some(ProfileProjectIds {
                    project_ids: self.project_ids.iter().map(ToString::to_string).collect(),
                }),
            }),
            update_mask: Some(FieldMask {
                paths: vec!["projects".to_owned()],
            }),
            preconditions: Some(ProfilePreconditions {
                projects: Some(ProfileProjectIds {
                    project_ids: self
                        .project_ids_observed
                        .iter()
                        .map(ToString::to_string)
                        .collect(),
                }),
            }),
        }
    }
}

pub(crate) fn use_update_profile(
    on_result: impl Fn(Result<(), RequestError>) + 'static,
) -> Action<UpdateProfile, ()> {
    let grpc_client = expect_context::<MimuxClient>();
    let query_client = expect_context::<QueryClient>();
    let on_result = Rc::new(on_result);

    Action::new_local(move |command: &UpdateProfile| {
        let grpc_client = grpc_client.clone();
        let query_client = query_client;
        let profile_id = command.profile_id;
        let request_value = command.clone().into_request();
        let on_result = Rc::clone(&on_result);
        async move {
            let result = update_profile(&grpc_client, request_value).await;
            reconcile_profile_after_update(query_client, profile_id, &result).await;
            on_result(result);
        }
    })
}

async fn update_profile(
    grpc_client: &MimuxClient,
    request_value: UpdateProfileRequest,
) -> Result<(), RequestError> {
    grpc_client
        .profiles()
        .update_profile(request(request_value))
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project_id(value: &str) -> ProjectId {
        ProjectId::try_new(value.to_owned()).unwrap()
    }

    #[test]
    fn request_selects_only_the_projects_field_and_carries_the_observed_order() {
        let request = UpdateProfile {
            profile_id: ProfileId::try_new(7).unwrap(),
            project_ids: vec![project_id("TWO"), project_id("ONE")],
            project_ids_observed: vec![project_id("ONE"), project_id("TWO")],
        }
        .into_request();

        assert_eq!(request.update_mask.unwrap().paths, ["projects"]);
        assert_eq!(
            request.changes.unwrap().projects.unwrap().project_ids,
            ["TWO", "ONE"]
        );
        assert_eq!(
            request.preconditions.unwrap().projects.unwrap().project_ids,
            ["ONE", "TWO"]
        );
    }
}
