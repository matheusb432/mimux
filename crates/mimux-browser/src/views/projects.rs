//! Managed-project catalog, settings, appearance, and API operations.

pub(crate) mod api;
pub(crate) mod project_appearance;
pub(crate) mod project_icon_catalog;
pub(crate) mod project_settings_view;
pub(crate) mod project_terminal_tab_title;
pub(crate) mod workspace_navigation;

use mimux_models::Project;

/// Keeps only projects that product consumers may expose outside catalog management.
pub(crate) fn active_projects(projects: impl IntoIterator<Item = Project>) -> Vec<Project> {
    projects.into_iter().filter(Project::is_active).collect()
}

#[cfg(test)]
mod tests {
    use mimux_models::{ProjectId, ProjectMuxSessionName, ProjectName, ProjectPath, ProjectStatus};

    use super::*;

    fn project(project_id: &str, status: ProjectStatus) -> Project {
        Project::new(
            ProjectId::try_new(project_id.to_owned()).unwrap(),
            ProjectName::try_new(format!("{project_id} name")).unwrap(),
            ProjectMuxSessionName::try_new(project_id.to_ascii_lowercase()).unwrap(),
            ProjectPath::try_new(format!("/srv/{}", project_id.to_ascii_lowercase()).into())
                .unwrap(),
            None,
            status,
        )
    }

    #[test]
    fn product_catalog_excludes_paused_projects() {
        let projects = [
            project("AA", ProjectStatus::Active),
            project("BB", ProjectStatus::PAUSED),
        ];

        assert_eq!(
            active_projects(projects)
                .into_iter()
                .map(|project| project.id().to_string())
                .collect::<Vec<_>>(),
            ["AA"]
        );
    }
}
