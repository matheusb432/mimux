use mimux_models::{
    Project, ProjectColor, ProjectId, ProjectMuxSessionName, ProjectName, ProjectPath,
};
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Errors returned by `GET /projects`.
#[derive(Clone, Debug, Deserialize, Eq, Error, PartialEq, Serialize, utoipa::ToSchema)]
#[serde(tag = "code", rename_all = "snake_case")]
pub enum ListProjectsApiError {
    #[error("the managed project source is unavailable")]
    Unavailable,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, utoipa::ToSchema)]
#[expect(
    clippy::struct_field_names,
    reason = "wire fields retain their semantic project qualifier"
)]
pub struct ProjectDto {
    pub project_id: ProjectId,
    pub project_name: ProjectName,
    pub project_mux_session_name: ProjectMuxSessionName,
    pub project_path: ProjectPath,
    pub project_color: ProjectColor,
}

impl From<&Project> for ProjectDto {
    fn from(project: &Project) -> Self {
        Self {
            project_id: project.id().clone(),
            project_name: project.title().clone(),
            project_mux_session_name: project.mux_session_name().clone(),
            project_path: project.path().clone(),
            project_color: project.color(),
        }
    }
}

impl From<ProjectDto> for Project {
    fn from(project: ProjectDto) -> Self {
        Self::new(
            project.project_id,
            project.project_name,
            project.project_mux_session_name,
            project.project_path,
            project.project_color,
        )
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use mimux_models::{ProjectColor, ProjectId, ProjectMuxSessionName, ProjectName, ProjectPath};

    use super::{ListProjectsApiError, ProjectDto};

    #[test]
    fn deserializes_validated_project_values() {
        let project = serde_json::from_str::<ProjectDto>(
            r##"{"project_id":"LOM","project_name":"loom","project_mux_session_name":"loom-tools","project_path":"/home/user/projects/loom","project_color":"#ef7c1a"}"##,
        )
        .expect("project JSON");

        assert_eq!(project.project_id, ProjectId::try_new("LOM").unwrap());
        assert_eq!(project.project_name, ProjectName::try_new("loom").unwrap());
        assert_eq!(
            project.project_mux_session_name,
            ProjectMuxSessionName::try_new("loom-tools").unwrap()
        );
        assert_eq!(
            project.project_path.as_ref(),
            Path::new("/home/user/projects/loom")
        );
        assert_eq!(
            project.project_color,
            ProjectColor::try_new("#ef7c1a").unwrap()
        );
    }

    #[test]
    fn deserialization_rejects_invalid_project_values() {
        for json in [
            r##"{"project_id":"INVALID","project_name":"loom","project_mux_session_name":"loom-tools","project_path":"/home/user/projects/loom","project_color":"#ef7c1a"}"##,
            r##"{"project_id":"LOM","project_name":"project","project_mux_session_name":"loom-tools","project_path":"/home/user/projects/loom","project_color":"#ef7c1a"}"##,
            r##"{"project_id":"LOM","project_name":"loom","project_mux_session_name":"Loom Tools","project_path":"/home/user/projects/loom","project_color":"#ef7c1a"}"##,
            r##"{"project_id":"LOM","project_name":"loom","project_mux_session_name":"loom-tools","project_path":"projects/loom","project_color":"#ef7c1a"}"##,
            r#"{"project_id":"LOM","project_name":"loom","project_mux_session_name":"loom-tools","project_path":"/home/user/projects/loom","project_color":"orange"}"#,
        ] {
            assert!(serde_json::from_str::<ProjectDto>(json).is_err(), "{json}");
        }
    }

    #[test]
    fn serializes_semantically_qualified_field_names() {
        let project = ProjectDto {
            project_id: ProjectId::try_new("LOM").unwrap(),
            project_name: ProjectName::try_new("loom").unwrap(),
            project_mux_session_name: ProjectMuxSessionName::try_new("loom-tools").unwrap(),
            project_path: ProjectPath::try_new("/home/user/projects/loom").unwrap(),
            project_color: ProjectColor::try_new("#ef7c1a").unwrap(),
        };

        assert_eq!(
            serde_json::to_string(&project).expect("project JSON"),
            r##"{"project_id":"LOM","project_name":"loom","project_mux_session_name":"loom-tools","project_path":"/home/user/projects/loom","project_color":"#ef7c1a"}"##
        );
    }

    #[test]
    fn list_projects_error_uses_a_stable_semantic_code() {
        assert_eq!(
            serde_json::to_string(&ListProjectsApiError::Unavailable).unwrap(),
            r#"{"code":"unavailable"}"#,
        );
        assert_eq!(
            serde_json::from_str::<ListProjectsApiError>(r#"{"code":"unavailable"}"#).unwrap(),
            ListProjectsApiError::Unavailable,
        );
    }
}
