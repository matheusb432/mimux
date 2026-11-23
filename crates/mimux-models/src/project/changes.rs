use super::{
    ProjectColor, ProjectFileIgnoreMode, ProjectMuxSessionName, ProjectName, ProjectPath,
    ProjectPushNotifications, ViewableFileExtensions,
    catalogue::{ProjectAffiliation, ProjectBuildDelivery, ProjectGitRemote, ProjectGroups},
    quick_read::ProjectQuickReadMode,
    upload_directory::ProjectUploadDirectory,
};
use crate::{PatchField, SetField, terminal_layout::ProjectTerminalLayout};

/// Selects the project metadata fields one update replaces or clears.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ProjectChanges {
    pub display_name: SetField<ProjectName>,
    pub directory: SetField<ProjectPath>,
    pub mux_session_name: SetField<ProjectMuxSessionName>,
    pub color: PatchField<ProjectColor>,
    pub viewable_extensions: SetField<ViewableFileExtensions>,
    pub quick_read_mode: SetField<ProjectQuickReadMode>,
    pub file_ignore_mode: SetField<ProjectFileIgnoreMode>,
    pub upload_directory: SetField<ProjectUploadDirectory>,
    pub terminal_layout: SetField<ProjectTerminalLayout>,
    pub push_notifications: SetField<ProjectPushNotifications>,
    pub git_remote: PatchField<ProjectGitRemote>,
    pub affiliation: SetField<ProjectAffiliation>,
    /// Replaces the project's groups as a whole.
    pub groups: SetField<ProjectGroups>,
    pub include_in_full_export: SetField<bool>,
    pub build_delivery: SetField<ProjectBuildDelivery>,
}

impl ProjectChanges {
    #[must_use]
    pub const fn is_unchanged(&self) -> bool {
        self.display_name.is_unchanged()
            && self.directory.is_unchanged()
            && self.mux_session_name.is_unchanged()
            && self.color.is_unchanged()
            && self.viewable_extensions.is_unchanged()
            && self.quick_read_mode.is_unchanged()
            && self.file_ignore_mode.is_unchanged()
            && self.upload_directory.is_unchanged()
            && self.push_notifications.is_unchanged()
            && self.terminal_layout.is_unchanged()
            && self.git_remote.is_unchanged()
            && self.affiliation.is_unchanged()
            && self.groups.is_unchanged()
            && self.include_in_full_export.is_unchanged()
            && self.build_delivery.is_unchanged()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn any_selected_field_makes_the_changes_effective() {
        assert!(ProjectChanges::default().is_unchanged());
        assert!(
            !ProjectChanges {
                color: PatchField::Clear,
                ..ProjectChanges::default()
            }
            .is_unchanged()
        );
        assert!(
            !ProjectChanges {
                push_notifications: SetField::Set(ProjectPushNotifications::Disabled),
                ..ProjectChanges::default()
            }
            .is_unchanged()
        );
    }
}
