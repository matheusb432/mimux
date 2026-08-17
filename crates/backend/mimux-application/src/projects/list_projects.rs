use mimux_models::Project;
use thiserror::Error;

use crate::ports::{ProjectClient, ProjectClientError};

#[derive(Debug)]
pub struct ListProjects;

#[derive(Debug, Error)]
pub enum ListProjectsError {
    #[error(transparent)]
    Unexpected(#[from] ProjectClientError),
}

#[cqrsy::query]
pub async fn execute(
    _query: ListProjects,
    projects: &impl ProjectClient,
) -> Result<Vec<Project>, ListProjectsError> {
    let mut projects = projects.list_projects().await?;
    projects.sort_by(|left, right| left.id().cmp(right.id()));
    Ok(projects)
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use mimux_models::{
        Project, ProjectColor, ProjectId, ProjectMuxSessionName, ProjectName, ProjectPath,
    };

    use super::{ListProjects, ListProjectsError};
    use crate::{
        ports::{ProjectClient, ProjectClientError},
        projects::list_projects,
    };

    struct ProjectClientStub {
        response: Mutex<Option<Result<Vec<Project>, ProjectClientError>>>,
    }

    impl ProjectClientStub {
        fn new(response: Result<Vec<Project>, ProjectClientError>) -> Self {
            Self {
                response: Mutex::new(Some(response)),
            }
        }
    }

    impl ProjectClient for ProjectClientStub {
        async fn list_projects(&self) -> Result<Vec<Project>, ProjectClientError> {
            self.response
                .lock()
                .expect("project client response lock")
                .take()
                .expect("one project discovery call")
        }
    }

    fn project(path: &str, id: &str, title: &str) -> Project {
        Project::new(
            ProjectId::try_new(id).expect("valid project ID"),
            ProjectName::try_new(title).expect("valid project name"),
            ProjectMuxSessionName::try_new(id.to_ascii_lowercase())
                .expect("valid project mux session name"),
            ProjectPath::try_new(path).expect("valid project path"),
            ProjectColor::default(),
        )
    }

    #[tokio::test]
    async fn lists_projects_sorted_by_project_id() {
        let client = ProjectClientStub::new(Ok(vec![
            project("/home/user/projects/zed", "ZED", "zed"),
            project("/home/user/projects/loom", "LOM", "loom"),
        ]));

        let projects = list_projects::execute(ListProjects, &client)
            .await
            .expect("project discovery");

        assert_eq!(
            projects,
            vec![
                project("/home/user/projects/loom", "LOM", "loom"),
                project("/home/user/projects/zed", "ZED", "zed"),
            ]
        );
    }

    #[tokio::test]
    async fn propagates_typed_discovery_failure() {
        let client = ProjectClientStub::new(Err(ProjectClientError::unavailable(
            "loom exited unsuccessfully",
            std::io::Error::other("fixture Loom failure"),
        )));

        let error = list_projects::execute(ListProjects, &client)
            .await
            .expect_err("discovery failure");

        assert!(matches!(
            error,
            ListProjectsError::Unexpected(ProjectClientError::Unavailable { message, .. })
            if message == "loom exited unsuccessfully"
        ));
    }
}
