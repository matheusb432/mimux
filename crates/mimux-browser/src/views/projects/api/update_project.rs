use std::rc::Rc;

use leptos::prelude::*;
use leptos_fetch::QueryClient;
use mimux_client::{MimuxClient, request};
use mimux_models::{ProjectChanges, ProjectId, ProjectUpdateWarnings};
use mimux_wire::{
    decode_project_update_warnings, encode_project_update_warnings,
    pb::{ErrorReason, UpdateProjectRequest},
};

use super::query::reconcile_project_queries_after_mutation;
use crate::shared::grpc::RequestError;

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct UpdateProject {
    project_id: ProjectId,
    changes: ProjectChanges,
    acknowledged_warnings: ProjectUpdateWarnings,
}

impl UpdateProject {
    pub(crate) fn new(project_id: ProjectId, changes: ProjectChanges) -> Self {
        Self {
            project_id,
            changes,
            acknowledged_warnings: ProjectUpdateWarnings::default(),
        }
    }

    pub(crate) fn warnings(&self) -> ProjectUpdateWarnings {
        ProjectUpdateWarnings::derive(&self.changes)
    }

    pub(crate) const fn changes(&self) -> &ProjectChanges {
        &self.changes
    }

    pub(crate) fn acknowledging(self, warnings: ProjectUpdateWarnings) -> Self {
        Self {
            acknowledged_warnings: warnings,
            ..self
        }
    }

    fn into_request(self) -> UpdateProjectRequest {
        UpdateProjectRequest {
            project_id: self.project_id.to_string(),
            changes: Some((&self.changes).into()),
            acknowledged_warnings: encode_project_update_warnings(&self.acknowledged_warnings),
        }
    }
}

pub(crate) fn unacknowledged_warnings(error: &RequestError) -> Option<ProjectUpdateWarnings> {
    if !error.has_api_reason(ErrorReason::ProjectUpdateWarningsUnacknowledged) {
        return None;
    }
    let detail = error.api_detail()?;
    decode_project_update_warnings(&detail.project_update_warnings, "project_update_warnings")
        .ok()
        .filter(|warnings| !warnings.is_empty())
}

async fn update_project(
    grpc_client: &MimuxClient,
    request_value: UpdateProjectRequest,
) -> Result<(), RequestError> {
    grpc_client
        .projects()
        .update_project(request(request_value))
        .await?;
    Ok(())
}

pub(crate) fn use_update_project(
    on_result: impl Fn(Result<(), RequestError>) + 'static,
) -> Action<UpdateProject, ()> {
    let grpc_client = expect_context::<MimuxClient>();
    let query_client = expect_context::<QueryClient>();
    let on_result = Rc::new(on_result);

    Action::new_local(move |input: &UpdateProject| {
        let grpc_client = grpc_client.clone();
        let query_client = query_client;
        let request_value = input.clone().into_request();
        let on_result = Rc::clone(&on_result);
        async move {
            let result = update_project(&grpc_client, request_value).await;
            on_result(result.clone());
            reconcile_project_queries_after_mutation(query_client, &grpc_client, &result).await;
        }
    })
}

#[cfg(test)]
mod tests {
    use mimux_models::{ProjectMuxSessionName, ProjectName, ProjectUpdateWarning, SetField};
    use mimux_wire::pb::ErrorDetail;

    use super::*;

    fn project_id() -> ProjectId {
        ProjectId::try_new("MUX".to_owned()).unwrap()
    }

    #[test]
    fn request_carries_only_the_selected_fields() {
        let update = UpdateProject::new(
            project_id(),
            ProjectChanges {
                display_name: SetField::Set(
                    ProjectName::try_new("Mimux browser".to_owned()).unwrap(),
                ),
                ..ProjectChanges::default()
            },
        );
        assert!(update.warnings().is_empty());

        let request = update.into_request();
        let changes = request.changes.unwrap();

        assert_eq!(changes.display_name.as_deref(), Some("Mimux browser"));
        assert_eq!(changes.mux_session_name, None);
        assert_eq!(changes.color, None);
        assert_eq!(changes.push_notifications, None);
        assert_eq!(request.acknowledged_warnings, Vec::<i32>::new());
    }

    #[test]
    fn session_rename_derives_a_warning_and_sends_its_acknowledgement() {
        let update = UpdateProject::new(
            project_id(),
            ProjectChanges {
                mux_session_name: SetField::Set(
                    ProjectMuxSessionName::try_new("mimux-phone".to_owned()).unwrap(),
                ),
                ..ProjectChanges::default()
            },
        );
        let warnings = update.warnings();

        assert_eq!(
            warnings.as_slice(),
            [ProjectUpdateWarning::MuxSessionRenamed]
        );
        let request = update.acknowledging(warnings).into_request();
        assert_eq!(
            request.acknowledged_warnings,
            [i32::from(
                mimux_wire::pb::ProjectUpdateWarning::MuxSessionRenamed
            )]
        );
    }

    #[test]
    fn server_reported_warnings_are_decoded_only_for_the_precondition_reason() {
        let precondition = RequestError::Api {
            detail: Box::new(ErrorDetail {
                reason: ErrorReason::ProjectUpdateWarningsUnacknowledged.into(),
                project_update_warnings: vec![i32::from(
                    mimux_wire::pb::ProjectUpdateWarning::DirectoryRenamed,
                )],
                ..ErrorDetail::default()
            }),
        };
        let conflict = RequestError::Api {
            detail: Box::new(ErrorDetail {
                reason: ErrorReason::ProjectMetadataConflict.into(),
                ..ErrorDetail::default()
            }),
        };

        assert_eq!(
            unacknowledged_warnings(&precondition).unwrap().as_slice(),
            [ProjectUpdateWarning::DirectoryRenamed]
        );
        assert_eq!(unacknowledged_warnings(&conflict), None);
        assert_eq!(unacknowledged_warnings(&RequestError::Timeout), None);
    }
}
