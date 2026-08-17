//! Projection from Loom's shared project catalogue into Mimux projects.

use std::path::{Path, PathBuf};

use loom_client::{
    ProjectClient as _,
    project::{self, cli::LoomCliClient},
};
use mimux_application::ports::{ProjectClient, ProjectClientError};
use mimux_models::{
    Project, ProjectColor, ProjectId, ProjectMuxSessionName, ProjectName, ProjectPath,
};

#[derive(Clone, Debug)]
pub struct ManagedProjectClient {
    client: LoomCliClient,
    home: PathBuf,
}

impl ManagedProjectClient {
    #[must_use]
    pub fn new(binary_path: impl Into<PathBuf>, home: impl Into<PathBuf>) -> Self {
        Self {
            client: LoomCliClient::new(binary_path),
            home: home.into(),
        }
    }
}

impl ProjectClient for ManagedProjectClient {
    async fn list_projects(&self) -> Result<Vec<Project>, ProjectClientError> {
        self.client
            .list_projects()
            .await
            .map_err(project_client_error_from_shared)?
            .into_iter()
            .map(|project| project_to_mimux(project, &self.home))
            .collect()
    }
}

fn project_to_mimux(project: project::Project, home: &Path) -> Result<Project, ProjectClientError> {
    let id = ProjectId::try_new(project.id.to_string())
        .map_err(|source| invalid_project_data("ID", source))?;
    let title = ProjectName::try_new(project.title.to_string())
        .map_err(|source| invalid_project_data("title", source))?;
    let mux_session_name = ProjectMuxSessionName::try_new(project.mux_session_name.to_string())
        .map_err(|source| invalid_project_data("mux session name", source))?;
    let path = ProjectPath::try_new(project.source.resolve_directory(home))
        .map_err(|source| invalid_project_data("path", source))?;
    let color = project
        .color
        .map(|color| {
            ProjectColor::try_new(color.to_string())
                .map_err(|source| invalid_project_data("color", source))
        })
        .transpose()?
        .unwrap_or_default();

    Ok(Project::new(id, title, mux_session_name, path, color))
}

fn project_client_error_from_shared(error: loom_client::ProjectClientError) -> ProjectClientError {
    match error {
        loom_client::ProjectClientError::Unavailable { message, source } => {
            ProjectClientError::Unavailable { message, source }
        }
        loom_client::ProjectClientError::InvalidData { message, source } => {
            ProjectClientError::InvalidData { message, source }
        }
    }
}

fn invalid_project_data(
    field: &'static str,
    source: impl std::error::Error + Send + Sync + 'static,
) -> ProjectClientError {
    ProjectClientError::invalid_data(
        format!("Loom project {field} is incompatible with Mimux"),
        source,
    )
}

#[cfg(test)]
mod tests {
    use std::{io, path::Path};

    use loom_client::project::{
        self, ProjectAffiliation, ProjectDirectorySource, ProjectGroups, ProjectId,
        ProjectMuxSessionName, ProjectName, ProjectStatus,
    };
    use mimux_application::ports::ProjectClientError;

    use super::{project_client_error_from_shared, project_to_mimux};

    #[test]
    fn projects_shared_metadata_into_mimux_concerns() {
        let project = shared_project(Some("#123456"));

        let project = project_to_mimux(project, Path::new("/home/u")).expect("Mimux project");

        assert_eq!(project.id().as_ref(), "MUX");
        assert_eq!(project.title().as_ref(), "mimux");
        assert_eq!(project.mux_session_name().as_ref(), "mimux-work");
        assert_eq!(project.path().as_path(), Path::new("/home/u/projects/mimux"));
        assert_eq!(project.color().to_string(), "#123456");
    }

    #[test]
    fn missing_shared_color_uses_the_mimux_default() {
        let project = shared_project(None);

        let project = project_to_mimux(project, Path::new("/home/u")).expect("Mimux project");

        assert_eq!(project.color(), mimux_models::ProjectColor::default());
    }

    #[test]
    fn preserves_shared_error_classification_and_source() {
        let error =
            project_client_error_from_shared(loom_client::ProjectClientError::invalid_data(
                "validating Loom project data",
                io::Error::new(io::ErrorKind::InvalidData, "fixture data is invalid"),
            ));

        let ProjectClientError::InvalidData { message, source } = error else {
            panic!("shared invalid data changed classification");
        };
        assert_eq!(message, "validating Loom project data");
        assert_eq!(source.to_string(), "fixture data is invalid");
    }

    fn shared_project(color: Option<&str>) -> project::Project {
        project::Project {
            id: ProjectId::try_new("MUX").expect("fixture project ID is valid"),
            title: ProjectName::try_new("mimux").expect("fixture project name is valid"),
            source: ProjectDirectorySource::try_from_home_relative_path("projects/mimux")
                .expect("fixture project source is valid")
                .into(),
            git_remote: None,
            mux_session_name: ProjectMuxSessionName::try_new("mimux-work")
                .expect("fixture mux session name is valid"),
            status: ProjectStatus::Active,
            affiliation: ProjectAffiliation::Personal,
            color: color.map(|color| {
                project::ProjectColor::try_new(color).expect("fixture project color is valid")
            }),
            groups: ProjectGroups::default(),
        }
    }
}
