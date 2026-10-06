//! Managed-project catalog, settings, appearance, and API operations.

pub(crate) mod api;
pub(crate) mod project_appearance;
pub(crate) mod project_icon_catalog;
pub(crate) mod project_settings_view;
pub(crate) mod project_terminal_tab_title;
pub(crate) mod workspace_navigation;

use mimux_models::{
    NewProject, Project, ProjectChanges, ProjectFileIgnoreMode, ProjectId, ProjectMuxSessionName,
    ProjectName, ProjectPath, ProjectPushNotifications, ProjectQuickReadMode, SetField,
    ViewableFileExtensions, project::upload_directory::ProjectUploadDirectory,
};

/// Validated metadata a project form submits for creation or previews after an update.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct ProjectMetadata {
    pub(crate) display_name: ProjectName,
    pub(crate) directory: ProjectPath,
    pub(crate) mux_session_name: ProjectMuxSessionName,
    pub(crate) viewable_extensions: ViewableFileExtensions,
    pub(crate) quick_read_mode: ProjectQuickReadMode,
    pub(crate) file_ignore_mode: ProjectFileIgnoreMode,
    pub(crate) upload_directory: ProjectUploadDirectory,
    pub(crate) terminal_layout: mimux_models::terminal_layout::ProjectTerminalLayout,
    pub(crate) push_notifications: ProjectPushNotifications,
}

impl ProjectMetadata {
    /// Selects every field whose submitted value differs from the stored project.
    pub(crate) fn changes_from(self, project: &Project) -> ProjectChanges {
        ProjectChanges {
            quick_read_mode: SetField::edit(&project.quick_read_mode(), self.quick_read_mode),
            terminal_layout: SetField::edit(&project.terminal_layout(), self.terminal_layout),
            display_name: SetField::edit(project.display_name(), self.display_name),
            directory: SetField::edit(project.path(), self.directory),
            mux_session_name: SetField::edit(project.mux_session_name(), self.mux_session_name),
            viewable_extensions: SetField::edit(
                project.viewable_extensions(),
                self.viewable_extensions,
            ),
            file_ignore_mode: SetField::edit(&project.file_ignore_mode(), self.file_ignore_mode),
            upload_directory: SetField::edit(project.upload_directory(), self.upload_directory),
            push_notifications: SetField::edit(
                &project.push_notifications(),
                self.push_notifications,
            ),
            ..ProjectChanges::default()
        }
    }

    /// Completes the metadata into a project to create; the form chooses no project color.
    pub(crate) fn into_new_project(self, id: ProjectId) -> NewProject {
        NewProject {
            quick_read_mode: self.quick_read_mode,
            id,
            display_name: self.display_name,
            directory: self.directory,
            mux_session_name: self.mux_session_name,
            color: None,
            viewable_extensions: self.viewable_extensions,
            file_ignore_mode: self.file_ignore_mode,
            upload_directory: self.upload_directory,
            terminal_layout: self.terminal_layout,
            push_notifications: self.push_notifications,
        }
    }

    /// Returns the metadata as it will read once the changes are stored.
    pub(crate) fn with_changes(mut self, changes: ProjectChanges) -> Self {
        changes.quick_read_mode.apply(&mut self.quick_read_mode);
        changes.terminal_layout.apply(&mut self.terminal_layout);
        changes.display_name.apply(&mut self.display_name);
        changes.directory.apply(&mut self.directory);
        changes.mux_session_name.apply(&mut self.mux_session_name);
        changes
            .viewable_extensions
            .apply(&mut self.viewable_extensions);
        changes.file_ignore_mode.apply(&mut self.file_ignore_mode);
        changes.upload_directory.apply(&mut self.upload_directory);
        changes
            .push_notifications
            .apply(&mut self.push_notifications);
        self
    }
}

impl From<&Project> for ProjectMetadata {
    fn from(project: &Project) -> Self {
        Self {
            terminal_layout: project.terminal_layout(),
            quick_read_mode: project.quick_read_mode(),
            display_name: project.display_name().clone(),
            directory: project.path().clone(),
            mux_session_name: project.mux_session_name().clone(),
            viewable_extensions: project.viewable_extensions().clone(),
            file_ignore_mode: project.file_ignore_mode(),
            upload_directory: project.upload_directory().clone(),
            push_notifications: project.push_notifications(),
        }
    }
}

/// Keeps only projects that product consumers may expose outside catalog management.
pub(crate) fn active_projects(projects: impl IntoIterator<Item = Project>) -> Vec<Project> {
    projects.into_iter().filter(Project::is_active).collect()
}

#[cfg(test)]
mod tests {
    use mimux_models::ProjectStatus;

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
            project("BB", ProjectStatus::Paused),
        ];

        assert_eq!(
            active_projects(projects)
                .into_iter()
                .map(|project| project.id().to_string())
                .collect::<Vec<_>>(),
            ["AA"]
        );
    }

    #[test]
    fn unchanged_metadata_selects_no_fields() {
        let project = project("MUX", ProjectStatus::Active);

        assert!(
            ProjectMetadata::from(&project)
                .changes_from(&project)
                .is_unchanged()
        );
    }

    #[test]
    fn edited_fields_are_selected_and_apply_back_onto_the_metadata() {
        let project = project("MUX", ProjectStatus::Active);
        let edited = ProjectMetadata {
            mux_session_name: ProjectMuxSessionName::try_new("mux-phone".to_owned()).unwrap(),
            push_notifications: ProjectPushNotifications::Disabled,
            ..ProjectMetadata::from(&project)
        };

        let changes = edited.clone().changes_from(&project);

        assert_eq!(
            changes.mux_session_name,
            SetField::Set(ProjectMuxSessionName::try_new("mux-phone".to_owned()).unwrap())
        );
        assert_eq!(
            changes.push_notifications,
            SetField::Set(ProjectPushNotifications::Disabled)
        );
        assert!(changes.display_name.is_unchanged());
        assert_eq!(
            ProjectMetadata::from(&project).with_changes(changes),
            edited
        );
    }
}
