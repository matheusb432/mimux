use std::rc::Rc;

use leptos::prelude::*;
use leptos_fetch::QueryClient;
use mimux_client::{MimuxClient, projects::unacknowledged_project_warnings};
use mimux_models::{ProjectChanges, ProjectId, ProjectUpdateWarnings};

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
}

pub(crate) fn unacknowledged_warnings(error: &RequestError) -> Option<ProjectUpdateWarnings> {
    unacknowledged_project_warnings(error.api_detail()?)
}

pub(crate) fn use_update_project(
    on_result: impl Fn(Result<(), RequestError>) + 'static,
) -> Action<UpdateProject, ()> {
    let grpc_client = expect_context::<MimuxClient>();
    let query_client = expect_context::<QueryClient>();
    let on_result = Rc::new(on_result);

    Action::new_local(move |input: &UpdateProject| {
        let grpc_client = grpc_client.clone();
        let input = input.clone();
        let on_result = Rc::clone(&on_result);
        async move {
            let result = grpc_client
                .update_project(
                    &input.project_id,
                    &input.changes,
                    &input.acknowledged_warnings,
                )
                .await
                .map_err(RequestError::from);
            on_result(result.clone());
            reconcile_project_queries_after_mutation(query_client, &grpc_client, &result).await;
        }
    })
}

#[cfg(test)]
mod tests {
    use mimux_models::{ProjectMuxSessionName, ProjectUpdateWarning, SetField};

    use super::*;

    #[test]
    fn session_rename_derives_a_warning_and_acknowledges_it() {
        let update = UpdateProject::new(
            ProjectId::try_new("MUX".to_owned()).unwrap(),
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
        assert_eq!(
            update.acknowledging(warnings.clone()).acknowledged_warnings,
            warnings
        );
    }
}
