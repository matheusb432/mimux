use std::fmt;

use pwf_models::project::{Project, ProjectIdentity, ProjectSelector};
use pwf_wire::project::{GetProject, SelectProject};

use crate::{
    ports::project_store::ProjectStore,
    project::{get_project::GetProjectError, list_projects::ListProjectsError},
};

#[derive(Debug, thiserror::Error)]
pub enum SelectProjectError {
    #[error("project not found: \"{selector}\"; {choices}")]
    ProjectNotFound {
        selector: ProjectSelector,
        choices: ProjectChoices,
    },
    #[error("{context}: {source}")]
    Unexpected {
        context: &'static str,
        #[source]
        source: anyhow::Error,
    },
}

/// The eligible projects a not-found selection lists, in title order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectChoices(Vec<ProjectIdentity>);

impl ProjectChoices {
    pub fn iter(&self) -> impl ExactSizeIterator<Item = &ProjectIdentity> {
        self.0.iter()
    }
}

impl fmt::Display for ProjectChoices {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.0.is_empty() {
            return formatter.write_str("no projects are registered");
        }
        formatter.write_str("use an ID or name from: ")?;
        for (index, project) in self.0.iter().enumerate() {
            if index > 0 {
                formatter.write_str(", ")?;
            }
            write!(formatter, "{} ({})", project.id(), project.title())?;
        }
        Ok(())
    }
}

/// Reads the project with the selector's ID, else the one whose title it names.
#[cqrsy::query]
pub async fn execute(
    query: SelectProject,
    projects: &impl ProjectStore,
) -> Result<Project, SelectProjectError> {
    let SelectProject { selector, status } = query;
    if let Some(id) = selector.id() {
        match projects.get_project(GetProject::new(id, status)).await {
            Ok(project) => return Ok(project),
            Err(GetProjectError::ProjectNotFound { .. } | GetProjectError::ProjectNotActive(_)) => {
            }
            Err(GetProjectError::Unexpected { context, source }) => {
                return Err(SelectProjectError::Unexpected { context, source });
            }
        }
    }
    let mut listed = projects.list_projects(status).await.map_err(
        |ListProjectsError::Unexpected { context, source }| SelectProjectError::Unexpected {
            context,
            source,
        },
    )?;
    if let Some(index) = listed
        .iter()
        .position(|project| selector.matches_title(&project.title))
    {
        return Ok(listed.swap_remove(index));
    }
    Err(not_found(selector, listed))
}

fn not_found(selector: ProjectSelector, listed: Vec<Project>) -> SelectProjectError {
    SelectProjectError::ProjectNotFound {
        selector,
        choices: ProjectChoices(
            listed
                .into_iter()
                .map(|project| ProjectIdentity::new(project.id, project.title))
                .collect(),
        ),
    }
}
