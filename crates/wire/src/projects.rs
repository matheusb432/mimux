use models::{Project, ProjectError};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ProjectDto {
    pub tab: String,
    pub path: String,
}

impl From<&Project> for ProjectDto {
    fn from(project: &Project) -> Self {
        Self {
            tab: project.session_name().as_ref().to_string(),
            path: project.path().display().to_string(),
        }
    }
}

impl TryFrom<ProjectDto> for Project {
    type Error = ProjectError;

    fn try_from(project: ProjectDto) -> Result<Self, Self::Error> {
        Self::try_new(project.path.into(), project.tab)
    }
}

#[cfg(test)]
mod tests {
    use super::ProjectDto;

    #[test]
    fn serializes_the_existing_project_json_shape() {
        let project = ProjectDto {
            tab: "loom".into(),
            path: "/home/user/projects/loom".into(),
        };

        assert_eq!(
            serde_json::to_string(&project).expect("project JSON"),
            r#"{"tab":"loom","path":"/home/user/projects/loom"}"#
        );
        assert_eq!(
            serde_json::from_str::<ProjectDto>(r#"{"tab":"loom","path":"/home/user/projects/loom"}"#)
                .expect("project JSON"),
            project
        );
    }

    #[test]
    fn conversion_into_a_model_rejects_relative_paths() {
        let project = ProjectDto {
            tab: "loom".into(),
            path: "projects/loom".into(),
        };

        assert!(models::Project::try_from(project).is_err());
    }
}
