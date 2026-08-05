use mimux_models::Project;
use thiserror::Error;

use crate::ports::{ProjectClient, ProjectClientError};

#[derive(Debug)]
pub struct ListProjects;

#[derive(Debug, Error)]
pub enum Error {
    #[error(transparent)]
    ProjectClient(#[from] ProjectClientError),
}

#[cqrsy::query]
pub fn execute(_query: ListProjects, projects: &impl ProjectClient) -> Result<Vec<Project>, Error> {
    let mut projects = projects.list_projects()?;
    projects.sort_by(|left, right| {
        left.session_name()
            .as_ref()
            .cmp(right.session_name().as_ref())
    });
    Ok(projects)
}

#[cfg(test)]
mod tests {
    use std::{path::PathBuf, sync::Mutex};

    use mimux_models::Project;

    use super::{Error, ListProjects};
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
        fn list_projects(&self) -> Result<Vec<Project>, ProjectClientError> {
            self.response
                .lock()
                .expect("project client response lock")
                .take()
                .expect("one project discovery call")
        }
    }

    fn project(path: &str, session_name: &str) -> Project {
        Project::try_new(PathBuf::from(path), session_name).expect("valid project")
    }

    #[test]
    fn lists_projects_sorted_by_terminal_identity() {
        let client = ProjectClientStub::new(Ok(vec![
            project("/home/user/projects/zed", "zed"),
            project("/home/user/projects/loom", "loom"),
        ]));

        let projects = list_projects::execute(ListProjects, &client).expect("project discovery");

        assert_eq!(
            projects,
            vec![
                project("/home/user/projects/loom", "loom"),
                project("/home/user/projects/zed", "zed"),
            ]
        );
    }

    #[test]
    fn propagates_typed_discovery_failure() {
        let client = ProjectClientStub::new(Err(ProjectClientError::Unavailable {
            message: "loom exited unsuccessfully".into(),
        }));

        let error = list_projects::execute(ListProjects, &client).expect_err("discovery failure");

        assert!(matches!(
            error,
            Error::ProjectClient(ProjectClientError::Unavailable { message })
            if message == "loom exited unsuccessfully"
        ));
    }
}
