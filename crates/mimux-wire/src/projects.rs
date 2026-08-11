use mimux_models::{
    Project, ProjectColor, ProjectColorError, ProjectError, ProjectId, ProjectIdError,
    ProjectMuxSessionName, ProjectMuxSessionNameError, ProjectName, ProjectNameError,
};
use serde::{Deserialize, Serialize};
use thiserror::Error;

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, utoipa::ToSchema)]
pub struct ProjectDto {
    pub id: String,
    pub title: String,
    pub mux_session_name: String,
    pub path: String,
    pub color: String,
}

impl From<&Project> for ProjectDto {
    fn from(project: &Project) -> Self {
        Self {
            id: project.id().to_string(),
            title: project.title().to_string(),
            mux_session_name: project.mux_session_name().to_string(),
            path: project.path().display().to_string(),
            color: project.color().to_string(),
        }
    }
}

impl TryFrom<ProjectDto> for Project {
    type Error = ProjectDtoError;

    fn try_from(project: ProjectDto) -> Result<Self, Self::Error> {
        Ok(Self::try_new(
            ProjectId::try_new(project.id)?,
            ProjectName::try_new(project.title)?,
            ProjectMuxSessionName::try_new(project.mux_session_name)?,
            project.path.into(),
            ProjectColor::try_new(project.color)?,
        )?)
    }
}

#[derive(Debug, Error)]
pub enum ProjectDtoError {
    #[error(transparent)]
    Color(#[from] ProjectColorError),
    #[error(transparent)]
    Id(#[from] ProjectIdError),
    #[error(transparent)]
    Name(#[from] ProjectNameError),
    #[error(transparent)]
    MuxSessionName(#[from] ProjectMuxSessionNameError),
    #[error(transparent)]
    Project(#[from] ProjectError),
}

#[cfg(test)]
mod tests {
    use super::ProjectDto;

    #[test]
    fn serializes_the_project_json_shape() {
        let project = ProjectDto {
            id: "LOM".into(),
            title: "loom".into(),
            mux_session_name: "loom-tools".into(),
            path: "/home/user/projects/loom".into(),
            color: "#ef7c1a".into(),
        };

        assert_eq!(
            serde_json::to_string(&project).expect("project JSON"),
            r##"{"id":"LOM","title":"loom","mux_session_name":"loom-tools","path":"/home/user/projects/loom","color":"#ef7c1a"}"##
        );
        assert_eq!(
            serde_json::from_str::<ProjectDto>(
                r##"{"id":"LOM","title":"loom","mux_session_name":"loom-tools","path":"/home/user/projects/loom","color":"#ef7c1a"}"##,
            )
            .expect("project JSON"),
            project
        );
    }

    #[test]
    fn conversion_into_a_model_rejects_relative_paths() {
        let project = ProjectDto {
            id: "LOM".into(),
            title: "loom".into(),
            mux_session_name: "loom-tools".into(),
            path: "projects/loom".into(),
            color: "#ef7c1a".into(),
        };

        assert!(mimux_models::Project::try_from(project).is_err());
    }
}
