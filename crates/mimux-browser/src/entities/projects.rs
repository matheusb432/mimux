//! Managed-project catalog state and operations.

pub(crate) mod api;

use mimux_models::{
    Project, ProjectFileIgnoreMode, ProjectMuxSessionName, ProjectName, ProjectPath,
    ViewableFileExtensions,
};

/// Validated metadata shared by project creation and updates.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct ProjectMetadata {
    pub(crate) display_name: ProjectName,
    pub(crate) directory: ProjectPath,
    pub(crate) mux_session_name: ProjectMuxSessionName,
    pub(crate) viewable_extensions: ViewableFileExtensions,
    pub(crate) file_ignore_mode: ProjectFileIgnoreMode,
}

impl From<&Project> for ProjectMetadata {
    fn from(project: &Project) -> Self {
        Self {
            display_name: project.display_name().clone(),
            directory: project.path().clone(),
            mux_session_name: project.mux_session_name().clone(),
            viewable_extensions: project.viewable_extensions().clone(),
            file_ignore_mode: project.file_ignore_mode(),
        }
    }
}

/// Keeps only projects that product consumers may expose outside catalog management.
pub(crate) fn enabled_projects(projects: impl IntoIterator<Item = Project>) -> Vec<Project> {
    projects.into_iter().filter(Project::is_enabled).collect()
}

#[cfg(test)]
mod tests {
    use mimux_models::{ProjectId, ProjectStatus};

    use super::*;

    fn project(project_id: &str, status: ProjectStatus) -> Project {
        Project::new(
            ProjectId::try_new(project_id).unwrap(),
            ProjectName::try_new(format!("{project_id} name")).unwrap(),
            ProjectMuxSessionName::try_new(project_id.to_ascii_lowercase()).unwrap(),
            ProjectPath::try_new(format!("/srv/{}", project_id.to_ascii_lowercase())).unwrap(),
            None,
            status,
        )
    }

    #[test]
    fn product_catalog_excludes_disabled_projects() {
        let projects = [
            project("AA", ProjectStatus::Enabled),
            project("BB", ProjectStatus::Disabled),
        ];

        assert_eq!(
            enabled_projects(projects)
                .into_iter()
                .map(|project| project.id().to_string())
                .collect::<Vec<_>>(),
            ["AA"]
        );
    }
}
