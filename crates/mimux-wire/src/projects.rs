use mimux_models::{Project, ProjectError};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ProjectDto {
    pub session_name: String,
    pub path: String,
}

impl From<&Project> for ProjectDto {
    fn from(project: &Project) -> Self {
        Self {
            session_name: project.session_name().as_ref().to_string(),
            path: project.path().display().to_string(),
        }
    }
}

impl TryFrom<ProjectDto> for Project {
    type Error = ProjectError;

    fn try_from(project: ProjectDto) -> Result<Self, Self::Error> {
        Self::try_new(project.path.into(), project.session_name)
    }
}

#[cfg(test)]
mod tests {
    use super::ProjectDto;

    #[test]
    fn serializes_the_project_json_shape() {
        let project = ProjectDto {
            session_name: "loom".into(),
            path: "/home/user/projects/loom".into(),
        };

        assert_eq!(
            serde_json::to_string(&project).expect("project JSON"),
            r#"{"session_name":"loom","path":"/home/user/projects/loom"}"#
        );
        assert_eq!(
            serde_json::from_str::<ProjectDto>(
                r#"{"session_name":"loom","path":"/home/user/projects/loom"}"#,
            )
            .expect("project JSON"),
            project
        );
    }

    #[test]
    fn conversion_into_a_model_rejects_relative_paths() {
        let project = ProjectDto {
            session_name: "loom".into(),
            path: "projects/loom".into(),
        };

        assert!(mimux_models::Project::try_from(project).is_err());
    }
}
