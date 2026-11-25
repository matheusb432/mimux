use super::{
    Project, ProjectFileIgnoreMode, ProjectId, ProjectMuxSessionName, ProjectName, ProjectPath,
    ProjectPushNotifications, ViewableFileExtensions, changes::ProjectChanges,
    new_project::NewProject, quick_read::ProjectQuickReadMode,
    upload_directory::ProjectUploadDirectory,
};
use crate::{SetField, terminal_layout::ProjectTerminalLayout};

/// Validated metadata a project form submits for creation or previews after an update.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ProjectMetadata {
    pub display_name: ProjectName,
    pub directory: ProjectPath,
    pub mux_session_name: ProjectMuxSessionName,
    pub viewable_extensions: ViewableFileExtensions,
    pub quick_read_mode: ProjectQuickReadMode,
    pub file_ignore_mode: ProjectFileIgnoreMode,
    pub upload_directory: ProjectUploadDirectory,
    pub terminal_layout: ProjectTerminalLayout,
    pub push_notifications: ProjectPushNotifications,
}

impl ProjectMetadata {
    /// Selects every field whose submitted value differs from the stored project.
    #[must_use]
    pub fn changes_from(self, project: &Project) -> ProjectChanges {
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
    #[must_use]
    pub fn into_new_project(self, id: ProjectId) -> NewProject {
        NewProject {
            quick_read_mode: self.quick_read_mode,
            viewable_extensions: self.viewable_extensions,
            file_ignore_mode: self.file_ignore_mode,
            upload_directory: self.upload_directory,
            terminal_layout: self.terminal_layout,
            push_notifications: self.push_notifications,
            ..NewProject::new(id, self.display_name, self.directory, self.mux_session_name)
        }
    }

    /// Returns the metadata as it will read once the changes are stored.
    #[must_use]
    pub fn with_changes(mut self, changes: ProjectChanges) -> Self {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ProjectStatus;

    fn project(project_id: &str) -> Project {
        Project::new(
            ProjectId::try_new(project_id.to_owned()).unwrap(),
            ProjectName::try_new(format!("{project_id} name")).unwrap(),
            ProjectMuxSessionName::try_new(project_id.to_ascii_lowercase()).unwrap(),
            ProjectPath::try_new(format!("/srv/{}", project_id.to_ascii_lowercase()).into())
                .unwrap(),
            None,
            ProjectStatus::Active,
        )
    }

    #[test]
    fn unchanged_metadata_selects_no_fields() {
        let project = project("MUX");

        assert!(
            ProjectMetadata::from(&project)
                .changes_from(&project)
                .is_unchanged()
        );
    }

    #[test]
    fn edited_fields_are_selected_and_apply_back_onto_the_metadata() {
        let project = project("MUX");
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
