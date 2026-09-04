use std::rc::Rc;

use leptos::prelude::*;
use leptos_fetch::QueryClient;
use mimux_client::{MimuxClient, request};
use mimux_models::{Project, ProjectId};
use mimux_wire::v1::{ProjectChanges, UpdateProjectRequest};
use prost_types::FieldMask;

use super::query::reconcile_project_queries_after_mutation;
use crate::{entities::projects::ProjectMetadata, shared::grpc::RequestError};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ProjectMetadataField {
    DisplayName,
    Directory,
    MuxSessionName,
    ViewableExtensions,
    FileIgnoreMode,
}

impl ProjectMetadataField {
    const fn path(self) -> &'static str {
        match self {
            Self::DisplayName => "display_name",
            Self::Directory => "directory",
            Self::MuxSessionName => "mux_session_name",
            Self::ViewableExtensions => "viewable_extensions",
            Self::FileIgnoreMode => "file_ignore_mode",
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct UpdateProject {
    project_id: ProjectId,
    metadata: ProjectMetadata,
    fields: Vec<ProjectMetadataField>,
}

impl UpdateProject {
    pub(crate) fn between(project: &Project, metadata: ProjectMetadata) -> Option<Self> {
        let mut fields = Vec::new();
        if project.display_name() != &metadata.display_name {
            fields.push(ProjectMetadataField::DisplayName);
        }
        if project.path() != &metadata.directory {
            fields.push(ProjectMetadataField::Directory);
        }
        if project.mux_session_name() != &metadata.mux_session_name {
            fields.push(ProjectMetadataField::MuxSessionName);
        }
        if project.viewable_extensions() != &metadata.viewable_extensions {
            fields.push(ProjectMetadataField::ViewableExtensions);
        }
        if project.file_ignore_mode() != metadata.file_ignore_mode {
            fields.push(ProjectMetadataField::FileIgnoreMode);
        }
        (!fields.is_empty()).then(|| Self {
            project_id: project.id().clone(),
            metadata,
            fields,
        })
    }

    fn into_request(self) -> UpdateProjectRequest {
        UpdateProjectRequest {
            project_id: self.project_id.to_string(),
            changes: Some(ProjectChanges {
                display_name: self.metadata.display_name.to_string(),
                directory: self.metadata.directory.to_string(),
                mux_session_name: self.metadata.mux_session_name.to_string(),
                color: None,
                viewable_extensions: self
                    .metadata
                    .viewable_extensions
                    .as_slice()
                    .iter()
                    .map(ToString::to_string)
                    .collect(),
                file_ignore_mode: mimux_wire::v1::ProjectFileIgnoreMode::from(
                    self.metadata.file_ignore_mode,
                )
                .into(),
            }),
            update_mask: Some(FieldMask {
                paths: self
                    .fields
                    .into_iter()
                    .map(ProjectMetadataField::path)
                    .map(str::to_owned)
                    .collect(),
            }),
        }
    }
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
            reconcile_project_queries_after_mutation(query_client, &result).await;
        }
    })
}

#[cfg(test)]
mod tests {
    use mimux_models::{
        ProjectMuxSessionName, ProjectName, ProjectPath, ProjectStatus, ViewableFileExtensions,
    };

    use super::*;

    fn project() -> Project {
        Project::new(
            ProjectId::try_new("MUX").unwrap(),
            ProjectName::try_new("Mimux").unwrap(),
            ProjectMuxSessionName::try_new("mimux").unwrap(),
            ProjectPath::try_new("/srv/mimux").unwrap(),
            None,
            ProjectStatus::Enabled,
        )
    }

    #[test]
    fn unchanged_metadata_skips_the_update_request() {
        assert_eq!(
            UpdateProject::between(&project(), (&project()).into()),
            None
        );
    }

    #[test]
    fn request_mask_contains_only_changed_fields() {
        let metadata = ProjectMetadata {
            display_name: ProjectName::try_new("Mimux browser").unwrap(),
            directory: ProjectPath::try_new("/srv/mimux").unwrap(),
            mux_session_name: ProjectMuxSessionName::try_new("mimux").unwrap(),
            viewable_extensions: ViewableFileExtensions::default(),
            file_ignore_mode: project().file_ignore_mode(),
        };

        let request = UpdateProject::between(&project(), metadata)
            .unwrap()
            .into_request();

        assert_eq!(request.update_mask.unwrap().paths, ["display_name"]);
        assert_eq!(request.changes.unwrap().color, None);
    }
}
