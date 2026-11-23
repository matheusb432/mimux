use super::{
    ProjectColor, ProjectFileIgnoreMode, ProjectId, ProjectMuxSessionName, ProjectName,
    ProjectPath, ProjectPushNotifications, ViewableFileExtensions,
    catalogue::{ProjectAffiliation, ProjectBuildDelivery, ProjectGitRemote, ProjectGroups},
    quick_read::ProjectQuickReadMode,
    upload_directory::ProjectUploadDirectory,
};
use crate::terminal_layout::ProjectTerminalLayout;

/// Describes a project to create, with every setting resolved.
///
/// Each field validates itself and no rule spans fields, so every combination is a valid project.
/// Callers start from [`NewProject::new`] for the settings they leave unchosen, which keeps
/// creation requests fully specified instead of splitting defaults between clients and server.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct NewProject {
    pub id: ProjectId,
    pub display_name: ProjectName,
    pub directory: ProjectPath,
    pub mux_session_name: ProjectMuxSessionName,
    pub color: Option<ProjectColor>,
    pub viewable_extensions: ViewableFileExtensions,
    pub quick_read_mode: ProjectQuickReadMode,
    pub file_ignore_mode: ProjectFileIgnoreMode,
    pub upload_directory: ProjectUploadDirectory,
    pub terminal_layout: ProjectTerminalLayout,
    pub push_notifications: ProjectPushNotifications,
    pub git_remote: Option<ProjectGitRemote>,
    pub affiliation: ProjectAffiliation,
    pub groups: ProjectGroups,
    pub include_in_full_export: bool,
    pub build_delivery: ProjectBuildDelivery,
}

impl NewProject {
    /// Creates a project without a color that uses every default setting.
    #[must_use]
    pub fn new(
        id: ProjectId,
        display_name: ProjectName,
        directory: ProjectPath,
        mux_session_name: ProjectMuxSessionName,
    ) -> Self {
        Self {
            id,
            display_name,
            directory,
            mux_session_name,
            color: None,
            viewable_extensions: ViewableFileExtensions::default(),
            quick_read_mode: ProjectQuickReadMode::default(),
            file_ignore_mode: ProjectFileIgnoreMode::default(),
            upload_directory: ProjectUploadDirectory::default(),
            terminal_layout: ProjectTerminalLayout::default(),
            push_notifications: ProjectPushNotifications::default(),
            git_remote: None,
            affiliation: ProjectAffiliation::default(),
            groups: ProjectGroups::default(),
            include_in_full_export: true,
            build_delivery: ProjectBuildDelivery::default(),
        }
    }
}
