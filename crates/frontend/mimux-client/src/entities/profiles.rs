//! Server-persisted terminal-profile state and operations.

mod api;
mod project_appearance;
mod project_icon_catalog;

pub(crate) use api::{
    AddProfileProjects, DeleteProfileProject, MoveProfileProject, MoveProfileProjectDirection,
    SetProfileFileAccess, SetProfileProjectAppearance, invalidate_profile_queries,
    use_add_profile_projects, use_create_profile, use_delete_profile, use_delete_profile_project,
    use_get_profiles, use_list_projects, use_move_profile_project, use_set_active_profile,
    use_set_profile_file_access, use_set_profile_project_appearance,
};
pub(crate) use project_appearance::{
    ProjectAppearanceMark, project_color_css, project_color_label, project_icon_label,
};
pub(crate) use project_icon_catalog::{PROJECT_ICON_OPTIONS, ProjectIconOption};
